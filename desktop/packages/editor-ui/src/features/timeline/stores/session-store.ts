import { create } from 'zustand'
import {
  classifySessionError,
  isRevisionConflictError,
  isTransportSessionError,
  type EditorCommand,
  type SessionBridge,
  type SessionDelta,
} from '@editor/host-bridge'
import { registerSessionContextSync } from './composition-navigation-store'
import type { TimelineCommand } from './commands/types'
import { formatTimelineCommandLabel } from './commands/labels'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
} from './session-projection'
import { notifyRefusedChange } from './session-refusal'
import { i18n } from '@/i18n'
import { seedSplitCuts } from './display-meta-seed'
import { useItemsStore } from './items-store'
import {
  ROOT_HISTORY_CONTEXT,
  TimelineSessionUnsettledError,
  TimelineTransactionActiveError,
  createSessionRuntime,
  isPostCommitSessionError,
  markPostCommitError,
  resetRuntimeTransactionBuffers,
  type SessionStore,
  type SubmitTypedCommandOptions,
} from './session-store-types'
import {
  activeCompositionArg,
  applyMarkerInOutSnapshot,
  captureMarkerInOutSnapshot,
  captureInsertProjectionGuard,
  commandReferencesMissingTarget,
  composeUiUndoRedo,
  getSessionBridge,
  mergeDisplayMeta,
  needsUiCompanionForCommand,
  packTypedCommand,
  projectSessionOrThrow,
  resolveBaseRevisionWithGuard,
  sameMarkerInOut,
  seedDisplayMeta,
  syncEntriesToEngineDepth,
} from './session-store-helpers'
import { createSessionLifecycleActions } from './session-store-lifecycle'
import { createSessionHistoryActions } from './session-store-history'

export {
  ROOT_HISTORY_CONTEXT,
  TimelineSessionUnsettledError,
  TimelineTransactionActiveError,
  isPostCommitSessionError,
  type DisplayMetaSeed,
  type DivergentJournalRecovery,
  type PendingJournalRecovery,
  type SessionHistoryEntry,
  type SubmitTypedCommandOptions,
  type UiMarkerInOutSnapshot,
} from './session-store-types'

const runtime = createSessionRuntime()

/** The `composition_id` a session command for the open timeline carries (`undefined` at the root). */
export function getActiveSessionCompositionId(): string | undefined {
  return activeCompositionArg(useSessionStore.getState().activeContextKey)
}

function ensureRecoveryListener(bridge: SessionBridge | undefined): void {
  if (!bridge?.onRecovered || runtime.subscribedRecoveryBridge === bridge) return
  runtime.unsubRecoveryBridge?.()
  runtime.subscribedRecoveryBridge = bridge
  runtime.unsubRecoveryBridge = bridge.onRecovered((event) => {
    useSessionStore.getState().onSessionRecovered(event)
  })
}

/**
 * Runs `task` after every queued bridge task. The task that drains the queue re-projects the
 * session first when a command skipped its projection, so its promise and `flush()` settle on
 * stores that show the session.
 */
function enqueueBridgeTask<T>(task: () => Promise<T>): Promise<T> {
  runtime.pendingBridgeTasks += 1
  if (runtime.pendingBridgeTasks === 1 && !useSessionStore.getState().hasPendingBridgeTasks) {
    useSessionStore.setState({ hasPendingBridgeTasks: true })
  }
  const run = async (): Promise<T> => {
    try {
      return await task()
    } finally {
      runtime.pendingBridgeTasks -= 1
      if (runtime.pendingBridgeTasks === 0) {
        if (runtime.projectionStale) await reprojectStaleSession()
        if (runtime.pendingBridgeTasks === 0 && useSessionStore.getState().hasPendingBridgeTasks) {
          useSessionStore.setState({ hasPendingBridgeTasks: false })
        }
      }
    }
  }
  const next = runtime.dispatchChain.then(run, run)
  runtime.dispatchChain = next.then(
    () => undefined,
    (err) => {
      console.error('[useSessionStore] bridge task failed:', err)
    },
  )
  return next
}

/**
 * Projects the session into the stores when a command skipped its projection, unless a transaction
 * is open or anything mutated meanwhile. Runs inside the bridge chain; a failure is logged, never
 * thrown, so the command that drained the queue still resolves as applied.
 */
async function reprojectStaleSession(): Promise<void> {
  const bridge = getSessionBridge()
  const settled = () => {
    const state = useSessionStore.getState()
    return state.sessionOpen && state.transactionDepth === 0 && runtime.pendingBridgeTasks === 0
  }
  if (!bridge || !settled()) return
  const epoch = runtime.mutationEpoch
  const gen = runtime.sessionGeneration
  const seqBeforeFetch = runtime.authoritativeAppliedSeq
  try {
    let json: string
    let rev: number | null = runtime.lastAcceptedRevision
    let undoDepth: number | null = null
    let redoDepth: number | null = null
    if (bridge.snapshot) {
      const compId = activeCompositionArg(useSessionStore.getState().activeContextKey)
      const snap = await bridge.snapshot(compId)
      json = snap.projectJson
      rev = snap.revision
      undoDepth = snap.undoDepth
      redoDepth = snap.redoDepth
    } else {
      json = await bridge.projectJson()
      if (typeof bridge.revision === 'function') {
        try {
          rev = await bridge.revision()
        } catch {
          // Keep lastAcceptedRevision if revision() is unavailable on this bridge mock.
        }
      }
    }
    if (runtime.mutationEpoch !== epoch || runtime.sessionGeneration !== gen || !settled()) return
    const currentMeta = useSessionStore.getState().displayMeta
    const projected = projectSessionOrThrow(json, currentMeta)
    runtime.projectionStale = false
    runtime.lastAcceptedDoc = projected
    runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqBeforeFetch)
    if (rev !== null) {
      runtime.lastAcceptedRevision = rev
      runtime.lastProjectedRevision = rev
    }
    useSessionStore.setState((state) => {
      const undoEntries =
        undoDepth !== null
          ? syncEntriesToEngineDepth(state.undoEntries, undoDepth)
          : state.undoEntries
      const redoEntries =
        redoDepth !== null
          ? syncEntriesToEngineDepth(state.redoEntries, redoDepth)
          : state.redoEntries
      const topUndo = undoEntries[undoEntries.length - 1]
      const topRedo = redoEntries[redoEntries.length - 1]
      return {
        ...(runtime.lastAcceptedRevision !== null ? { revision: runtime.lastAcceptedRevision } : {}),
        lastCommittedDoc: projected,
        displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
        ...(undoDepth !== null || redoDepth !== null
          ? {
              undoEntries,
              redoEntries,
              undoDepth: undoEntries.length,
              redoDepth: redoEntries.length,
              canUndo: undoEntries.length > 0,
              canRedo: redoEntries.length > 0,
              lastCommandType: topUndo?.command.type ?? null,
              undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
              redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
            }
          : {}),
      }
    })
  } catch (err) {
    console.error('[useSessionStore] re-projection failed:', err)
  }
}

/** Re-projects a stale session once nothing is queued, e.g. when a transaction ends. */
function reprojectWhenSettled(): void {
  if (!runtime.projectionStale || runtime.pendingBridgeTasks > 0) return
  void enqueueBridgeTask(async () => {})
}

export const useSessionStore = create<SessionStore>()((set, get) => {
  const actionCtx = {
    runtime,
    set,
    get,
    enqueueBridgeTask,
    ensureRecoveryListener,
  }
  const lifecycle = createSessionLifecycleActions(actionCtx)
  const history = createSessionHistoryActions(actionCtx, lifecycle.tryResyncSessionFromEngine)
  const { tryResyncSessionFromEngine, reopenRefusedSession } = lifecycle
  const { pushHistoryEntry, pushLabelEntry, dropHistoryEntry } = history

  return {
    revision: 0,
    canUndo: false,
    canRedo: false,
    undoDepth: 0,
    redoDepth: 0,
    lastCommandType: null,
    undoLabel: null,
    redoLabel: null,
    activeContextKey: ROOT_HISTORY_CONTEXT,
    historyByContext: {},
    undoEntries: [],
    redoEntries: [],
    pendingRecovery: null,
    divergentJournal: null,
    activeJournalPath: null,
    hasPendingBridgeTasks: false,
    sessionOpen: false,
    sessionRefusal: null,
    transactionDepth: 0,
    lastCommittedDoc: null,
    displayMeta: null,

    ...lifecycle.actions,
    ...history.actions,

    recordUiHistory: <T>(
      command: TimelineCommand,
      action: () => T,
      undoRedo?: { undo: () => void; redo: () => void },
    ): T => {
      const state = get()
      if (state.transactionDepth > 0) {
        runtime.transactionRecordedCommands.push(command)
        if (undoRedo) runtime.transactionUiUndoRedo.push(undoRedo)
        return action()
      }
      const beforeUi = captureMarkerInOutSnapshot()
      const result = action()
      const afterUi = captureMarkerInOutSnapshot()
      const nextMeta = mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta())
      if (undoRedo || !sameMarkerInOut(beforeUi, afterUi)) {
        pushHistoryEntry({
          command,
          timestamp: Date.now(),
          uiOnly: {
            before: beforeUi,
            after: afterUi,
            ...(undoRedo ? { undo: undoRedo.undo, redo: undoRedo.redo } : {}),
          },
        })
      }
      set({ displayMeta: nextMeta })
      return result
    },

    submitTypedCommand: <T = void>(
      command: EditorCommand | readonly EditorCommand[],
      meta: TimelineCommand,
      options?: SubmitTypedCommandOptions<T>,
    ): T => {
      const list = Array.isArray(command) ? [...command] : [command]
      const state = get()
      if (state.transactionDepth > 0) {
        runtime.transactionRecordedCommands.push(meta)
        runtime.transactionTypedCommands.push(...list)
        if (options?.crossScope) runtime.transactionTypedCrossScope = true
        if (options?.seed) {
          runtime.transactionTypedSeed = {
            tracksById: { ...runtime.transactionTypedSeed.tracksById, ...options.seed.tracksById },
            itemsById: { ...runtime.transactionTypedSeed.itemsById, ...options.seed.itemsById },
          }
        }
        if (options?.media) {
          runtime.transactionTypedMedia = { ...runtime.transactionTypedMedia, ...options.media }
        }
        if (options?.afterCommitUi) {
          runtime.transactionTypedAfterUi.push(options.afterCommitUi)
        }
        return (options?.optimisticApply ? options.optimisticApply() : undefined) as T
      }

      const beforeUi = captureMarkerInOutSnapshot()
      const result = (options?.optimisticApply ? options.optimisticApply() : undefined) as T
      const afterUi = captureMarkerInOutSnapshot()
      const uiChanged = !sameMarkerInOut(beforeUi, afterUi)

      const capturedMeta = captureUiDisplayMeta()
      const mergedMeta = mergeDisplayMeta(get().displayMeta, capturedMeta)
      const nextMeta = options?.seed ? seedDisplayMeta(mergedMeta, options.seed) : mergedMeta
      const optimisticDoc = buildCanonicalProjectSnapshot()
      set({
        displayMeta: nextMeta,
        ...(optimisticDoc ? { lastCommittedDoc: optimisticDoc } : {}),
      })

      if (list.length === 0) {
        if (uiChanged) {
          pushHistoryEntry({
            command: meta,
            timestamp: Date.now(),
            uiOnly: { before: beforeUi, after: afterUi },
          })
        }
        return result
      }

      const activeComp = activeCompositionArg(get().activeContextKey)
      const finalCmd = packTypedCommand(list, activeComp, Boolean(options?.crossScope))
      const bridge = getSessionBridge()
      const trackUiCompanion = needsUiCompanionForCommand(
        finalCmd,
        beforeUi,
        afterUi,
        Boolean(bridge && get().sessionOpen),
      )

      const resolvedMedia =
        options?.media ??
        (() => {
          const snap = buildCanonicalProjectSnapshot()
          return snap?.media && Object.keys(snap.media).length > 0 ? snap.media : undefined
        })()

      const afterCommitUi =
        options?.afterCommitUi || trackUiCompanion
          ? () => {
              if (trackUiCompanion) applyMarkerInOutSnapshot(afterUi)
              options?.afterCommitUi?.()
            }
          : undefined

      const handleRefusal = (err: unknown) => {
        if (
          !isTransportSessionError(err) &&
          !isRevisionConflictError(err) &&
          !isPostCommitSessionError(err)
        ) {
          runtime.projectionStale = true
          reprojectWhenSettled()
          if (options?.onRefusal) options.onRefusal(err)
          else notifyRefusedChange(err)
        }
      }

      if (bridge && !get().sessionOpen) {
        const afterDoc = buildCanonicalProjectSnapshot()
        const cmdEpoch = ++runtime.mutationEpoch
        const clearedRedo = get().redoEntries
        const entry = pushLabelEntry(meta)
        const leftRedo = get().redoEntries
        set({ ...(afterDoc ? { lastCommittedDoc: afterDoc } : {}), revision: get().revision + 1 })
        const ticket = ++runtime.editsWithoutSession
        const queuedGen = runtime.sessionGeneration
        const queuedAtRefusalEpoch = runtime.refusalEpoch
        const tracksAuthoritative = !options?.optimisticApply
        const insertGuard = captureInsertProjectionGuard(runtime, finalCmd)
        if (tracksAuthoritative) runtime.pendingAuthoritativeCommands += 1
        void enqueueBridgeTask(async () => {
          try {
            if (queuedGen !== runtime.sessionGeneration) return
            if (!get().sessionOpen) {
              if (runtime.refusedOpen && afterDoc && ticket === runtime.editsWithoutSession) {
                await reopenRefusedSession(bridge, afterDoc)
              }
              return
            }
            if (
              queuedAtRefusalEpoch !== runtime.refusalEpoch &&
              runtime.lastAcceptedDoc &&
              commandReferencesMissingTarget(finalCmd, runtime.lastAcceptedDoc, activeCompositionArg(get().activeContextKey))
            ) {
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              runtime.projectionStale = true
              return
            }
          const startRecoveryEpoch = runtime.recoveryEpoch
          let delta: SessionDelta
          try {
            delta = await bridge.applyCommand(
              finalCmd,
              resolveBaseRevisionWithGuard(runtime, undefined, insertGuard),
              resolvedMedia,
            )
          } catch (err) {
            if (queuedGen !== runtime.sessionGeneration) return
            const classified = classifySessionError(err)
            if (runtime.recoveryEpoch !== startRecoveryEpoch) {
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              runtime.projectionStale = true
              handleRefusal(classified)
              return
            }
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
              return
            }
            runtime.refusalEpoch += 1
            dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
            if (isRevisionConflictError(classified)) {
              await tryResyncSessionFromEngine(bridge, { syncDepth: true })
            } else {
              runtime.projectionStale = true
              handleRefusal(classified)
            }
            return
          }
          if (queuedGen !== runtime.sessionGeneration) return
          runtime.lastAcceptedRevision = delta.revision
          if (tracksAuthoritative) runtime.authoritativeAppliedSeq += 1
          const seqAfterApply = runtime.authoritativeAppliedSeq
          const applyDeferredSubmitUi = () => {
            if (options?.afterCommitUi) {
              const before = uiChanged ? beforeUi : captureMarkerInOutSnapshot()
              options.afterCommitUi()
              entry.uiCompanion = { before, after: captureMarkerInOutSnapshot() }
            } else if (uiChanged) {
              entry.uiCompanion = { before: beforeUi, after: afterUi }
            }
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
          }
          if (
            runtime.mutationEpoch === cmdEpoch &&
            runtime.recoveryEpoch === startRecoveryEpoch &&
            get().transactionDepth === 0
          ) {
            let json: string
            try {
              json = await bridge.projectJson()
            } catch {
              if (queuedGen !== runtime.sessionGeneration) return
              applyDeferredSubmitUi()
              return
            }
            if (queuedGen !== runtime.sessionGeneration) return
            if (
              runtime.mutationEpoch !== cmdEpoch ||
              runtime.recoveryEpoch !== startRecoveryEpoch ||
              get().transactionDepth > 0
            ) {
              applyDeferredSubmitUi()
              return
            }
            try {
              const currentMeta = get().displayMeta
              const projected = projectSessionOrThrow(json, currentMeta)
              if (afterCommitUi) {
                const before = uiChanged ? beforeUi : captureMarkerInOutSnapshot()
                afterCommitUi()
                entry.uiCompanion = { before, after: captureMarkerInOutSnapshot() }
              }
              runtime.projectionStale = false
              runtime.lastAcceptedDoc = projected
              runtime.lastProjectedRevision = delta.revision
              runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqAfterApply)
              set({
                revision: delta.revision,
                lastCommittedDoc: projected,
                displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
              })
            } catch {
              applyDeferredSubmitUi()
            }
          } else {
            applyDeferredSubmitUi()
          }
          } finally {
            if (tracksAuthoritative) {
              runtime.pendingAuthoritativeCommands = Math.max(0, runtime.pendingAuthoritativeCommands - 1)
            }
          }
        })
        return result
      }

      void get()
        .dispatchCommand(
          finalCmd,
          meta,
          resolvedMedia,
          undefined,
          options?.seed,
          afterCommitUi,
          trackUiCompanion ? beforeUi : undefined,
          undefined,
          Boolean(options?.optimisticApply),
        )
        .catch(handleRefusal)

      return result
    },

    dispatchCommand: async (
      command,
      meta,
      media,
      baseRevision,
      seed,
      afterCommitUi,
      uiCompanionBefore,
      uiCompanionUndoRedo,
      hasOptimisticMutation = false,
    ) => {
      const bridge = getSessionBridge()
      const entryMeta = meta ?? { type: command.op.toUpperCase() }
      const cmdEpoch = ++runtime.mutationEpoch
      const clearedRedo = get().redoEntries
      const entry = pushLabelEntry(entryMeta)
      const leftRedo = get().redoEntries
      if (seed) set((state) => ({ displayMeta: seedDisplayMeta(state.displayMeta, seed) }))
      if (!bridge) {
        if (afterCommitUi || uiCompanionUndoRedo) {
          const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
          afterCommitUi?.()
          entry.uiCompanion = {
            before,
            after: captureMarkerInOutSnapshot(),
            ...(uiCompanionUndoRedo ?? {}),
          }
        }
        set((state) => ({ revision: state.revision + 1 }))
        return null
      }
      const queuedGen = runtime.sessionGeneration
      const queuedAtRefusalEpoch = runtime.refusalEpoch
      const tracksAuthoritative = !hasOptimisticMutation
      const insertGuard = captureInsertProjectionGuard(runtime, command, baseRevision)
      if (tracksAuthoritative) runtime.pendingAuthoritativeCommands += 1
      return enqueueBridgeTask(async () => {
        try {
        if (queuedGen !== runtime.sessionGeneration) return null
        if (
          queuedAtRefusalEpoch !== runtime.refusalEpoch &&
          runtime.lastAcceptedDoc &&
          commandReferencesMissingTarget(
            command,
            runtime.lastAcceptedDoc,
            activeCompositionArg(get().activeContextKey),
          )
        ) {
          dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
          runtime.projectionStale = true
          return null
        }
        const startRecoveryEpoch = runtime.recoveryEpoch
        let delta: SessionDelta
        try {
          const effectiveBaseRevision = resolveBaseRevisionWithGuard(runtime, baseRevision, insertGuard)
          delta = await bridge.applyCommand(command, effectiveBaseRevision, media)
        } catch (err) {
          if (queuedGen !== runtime.sessionGeneration) return null
          const classified = classifySessionError(err)
          if (runtime.recoveryEpoch !== startRecoveryEpoch) {
            dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
            runtime.projectionStale = true
            throw classified
          }
          if (isTransportSessionError(classified)) {
            await tryResyncSessionFromEngine(bridge)
            throw classified
          }
          runtime.refusalEpoch += 1
          dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
          if (isRevisionConflictError(classified)) {
            await tryResyncSessionFromEngine(bridge, { syncDepth: true })
          } else if (hasOptimisticMutation) {
            runtime.projectionStale = true
          }
          throw classified
        }
        if (queuedGen !== runtime.sessionGeneration) return null
        if (runtime.recoveryEpoch !== startRecoveryEpoch) {
          runtime.lastAcceptedRevision = delta.revision
          if (tracksAuthoritative) runtime.authoritativeAppliedSeq += 1
          runtime.lastAcceptedDoc = null
          runtime.projectionStale = true
          if (delta.splitOrigins && delta.splitOrigins.length > 0) {
            const autoSeed = {
              itemsById: seedSplitCuts(
                useItemsStore.getState().items,
                delta.splitOrigins.map(([itemId, newItemId]) => ({ itemId, newItemId })),
              ),
            }
            set((state) => ({
              revision: Math.max(state.revision, delta.revision),
              displayMeta: seedDisplayMeta(state.displayMeta, autoSeed),
            }))
          } else {
            set((state) => ({ revision: Math.max(state.revision, delta.revision) }))
          }
          if (afterCommitUi || uiCompanionUndoRedo) {
            const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
            afterCommitUi?.()
            entry.uiCompanion = {
              before,
              after: captureMarkerInOutSnapshot(),
              ...(uiCompanionUndoRedo ?? {}),
            }
            set((state) => ({
              displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
            }))
          }
          return delta
        }
        runtime.lastAcceptedRevision = delta.revision
        if (tracksAuthoritative) runtime.authoritativeAppliedSeq += 1
        const seqAfterApply = runtime.authoritativeAppliedSeq
        if (delta.splitOrigins && delta.splitOrigins.length > 0) {
          const autoSeed = {
            itemsById: seedSplitCuts(
              useItemsStore.getState().items,
              delta.splitOrigins.map(([itemId, newItemId]) => ({ itemId, newItemId })),
            ),
          }
          set((state) => ({
            revision: Math.max(state.revision, delta.revision),
            displayMeta: seedDisplayMeta(state.displayMeta, autoSeed),
          }))
        } else {
          set((state) => ({ revision: Math.max(state.revision, delta.revision) }))
        }
        if (runtime.mutationEpoch === cmdEpoch && get().transactionDepth === 0) {
          let json: string
          try {
            json = await bridge.projectJson()
          } catch (fetchErr) {
            if (queuedGen !== runtime.sessionGeneration) return null
            const classified = classifySessionError(fetchErr)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
            } else {
              runtime.projectionStale = true
              runtime.lastAcceptedDoc = null
            }
            throw markPostCommitError(classified)
          }
          if (queuedGen !== runtime.sessionGeneration) return null
          if (
            runtime.mutationEpoch !== cmdEpoch ||
            runtime.recoveryEpoch !== startRecoveryEpoch ||
            get().transactionDepth > 0
          ) {
            if (afterCommitUi || uiCompanionUndoRedo) {
              const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
              afterCommitUi?.()
              entry.uiCompanion = {
                before,
                after: captureMarkerInOutSnapshot(),
                ...(uiCompanionUndoRedo ?? {}),
              }
              set((state) => ({
                displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
              }))
            }
            runtime.projectionStale = true
            try {
              runtime.lastAcceptedDoc = JSON.parse(json) as CanonicalProjectDoc
            } catch {
              runtime.lastAcceptedDoc = null
            }
            return delta
          }
          try {
            const currentMeta = get().displayMeta
            const projected = projectSessionOrThrow(json, currentMeta)
            if (afterCommitUi || uiCompanionUndoRedo) {
              const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
              afterCommitUi?.()
              entry.uiCompanion = {
                before,
                after: captureMarkerInOutSnapshot(),
                ...(uiCompanionUndoRedo ?? {}),
              }
            }
            runtime.projectionStale = false
            runtime.lastAcceptedDoc = projected
            runtime.lastProjectedRevision = delta.revision
            runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqAfterApply)
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (projErr) {
            // The command applied in the engine; keep the undo step and mark projection stale.
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            throw markPostCommitError(projErr)
          }
        } else {
          if (afterCommitUi || uiCompanionUndoRedo) {
            const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
            afterCommitUi?.()
            entry.uiCompanion = {
              before,
              after: captureMarkerInOutSnapshot(),
              ...(uiCompanionUndoRedo ?? {}),
            }
            set((state) => ({
              displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
            }))
          }
          // A newer mutation started while the session applied this command; snapshot the engine
          // doc and mark projection stale so the queue tail re-projects.
          runtime.projectionStale = true
          try {
            runtime.lastAcceptedDoc = JSON.parse(await bridge.projectJson()) as CanonicalProjectDoc
          } catch {
            runtime.lastAcceptedDoc = null
          }
        }
        return delta
        } finally {
          if (tracksAuthoritative) {
            runtime.pendingAuthoritativeCommands = Math.max(0, runtime.pendingAuthoritativeCommands - 1)
          }
        }
      })
    },

    beginTransaction: () => {
      const current = get().transactionDepth
      if (current === 0) {
        runtime.mutationEpoch += 1
        resetRuntimeTransactionBuffers(runtime)
        runtime.transactionStartDoc = get().lastCommittedDoc ?? buildCanonicalProjectSnapshot()
        runtime.transactionStartMeta = captureUiDisplayMeta()
        runtime.transactionStartUi = captureMarkerInOutSnapshot()
      }
      set({ transactionDepth: current + 1 })
    },

    commitTransaction: (command) => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth > 0) {
        return { committed: false, commands: [] }
      }
      const beforeUi = runtime.transactionStartUi ?? undefined
      const commands = [...runtime.transactionRecordedCommands]
      const typedCommands = [...runtime.transactionTypedCommands]
      const crossScope = runtime.transactionTypedCrossScope
      const seed = runtime.transactionTypedSeed
      const media = runtime.transactionTypedMedia
      const afterUis = [...runtime.transactionTypedAfterUi]
      const uiUndoRedoPairs = [...runtime.transactionUiUndoRedo]
      resetRuntimeTransactionBuffers(runtime)

      const composedUiUndoRedo = composeUiUndoRedo(uiUndoRedoPairs)

      if (typedCommands.length > 0) {
        const afterUi = captureMarkerInOutSnapshot()
        const uiChanged = beforeUi !== undefined && !sameMarkerInOut(beforeUi, afterUi)
        const hasSeed =
          Object.keys(seed.tracksById ?? {}).length > 0 ||
          Object.keys(seed.itemsById ?? {}).length > 0
        const hasMedia = Object.keys(media).length > 0
        const combinedAfterUi =
          afterUis.length > 0 || uiChanged
            ? () => {
                if (uiChanged) applyMarkerInOutSnapshot(afterUi)
                for (const fn of afterUis) fn()
              }
            : undefined
        const mergedMeta = mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta())
        const optimisticDoc = buildCanonicalProjectSnapshot()
        set({
          displayMeta: hasSeed ? seedDisplayMeta(mergedMeta, seed) : mergedMeta,
          ...(optimisticDoc ? { lastCommittedDoc: optimisticDoc } : {}),
        })
        const activeComp = activeCompositionArg(get().activeContextKey)
        const finalCmd = packTypedCommand(typedCommands, activeComp, crossScope)
        const resolvedMedia =
          hasMedia
            ? media
            : (() => {
                const snap = buildCanonicalProjectSnapshot()
                return snap?.media && Object.keys(snap.media).length > 0 ? snap.media : undefined
              })()
        const handleTxRefusal = (err: unknown) => {
          if (
            !isTransportSessionError(err) &&
            !isRevisionConflictError(err) &&
            !isPostCommitSessionError(err)
          ) {
            runtime.projectionStale = true
            reprojectWhenSettled()
            notifyRefusedChange(err)
          }
        }
        const bridge = getSessionBridge()
        if (bridge && !get().sessionOpen) {
          const afterDoc = buildCanonicalProjectSnapshot()
          const cmdEpoch = ++runtime.mutationEpoch
          const clearedRedo = get().redoEntries
          const entry = pushLabelEntry(command)
          const leftRedo = get().redoEntries
          set({
            ...(afterDoc ? { lastCommittedDoc: afterDoc } : {}),
            revision: get().revision + 1,
          })
          const ticket = ++runtime.editsWithoutSession
          const queuedGen = runtime.sessionGeneration
          const queuedAtRefusalEpoch = runtime.refusalEpoch
          const insertGuard = captureInsertProjectionGuard(runtime, finalCmd)
          void enqueueBridgeTask(async () => {
            if (queuedGen !== runtime.sessionGeneration) return
            if (!get().sessionOpen) {
              if (runtime.refusedOpen && afterDoc && ticket === runtime.editsWithoutSession) {
                await reopenRefusedSession(bridge, afterDoc)
              }
              return
            }
            if (
              queuedAtRefusalEpoch !== runtime.refusalEpoch &&
              runtime.lastAcceptedDoc &&
              commandReferencesMissingTarget(
                finalCmd,
                runtime.lastAcceptedDoc,
                activeCompositionArg(get().activeContextKey),
              )
            ) {
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              runtime.projectionStale = true
              return
            }
            const startRecoveryEpoch = runtime.recoveryEpoch
            let delta: SessionDelta
            try {
              delta = await bridge.applyCommand(
                finalCmd,
                resolveBaseRevisionWithGuard(runtime, undefined, insertGuard),
                resolvedMedia,
              )
            } catch (err) {
              if (queuedGen !== runtime.sessionGeneration) return
              const classified = classifySessionError(err)
              if (runtime.recoveryEpoch !== startRecoveryEpoch) {
                dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
                runtime.projectionStale = true
                handleTxRefusal(classified)
                return
              }
              if (isTransportSessionError(classified)) {
                await tryResyncSessionFromEngine(bridge)
                return
              }
              runtime.refusalEpoch += 1
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              if (isRevisionConflictError(classified)) {
                await tryResyncSessionFromEngine(bridge, { syncDepth: true })
              } else {
                runtime.projectionStale = true
                handleTxRefusal(classified)
              }
              return
            }
            if (queuedGen !== runtime.sessionGeneration) return
            runtime.lastAcceptedRevision = delta.revision
            const applyDeferredCommitUi = () => {
              if (afterUis.length > 0 || composedUiUndoRedo || uiChanged) {
                const before = uiChanged && beforeUi ? beforeUi : captureMarkerInOutSnapshot()
                for (const fn of afterUis) fn()
                entry.uiCompanion = {
                  before,
                  after: uiChanged ? afterUi : captureMarkerInOutSnapshot(),
                  ...(composedUiUndoRedo ?? {}),
                }
              }
              runtime.projectionStale = true
              runtime.lastAcceptedDoc = null
              set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
            }
            if (
              runtime.mutationEpoch === cmdEpoch &&
              runtime.recoveryEpoch === startRecoveryEpoch &&
              get().transactionDepth === 0
            ) {
              let json: string
              try {
                json = await bridge.projectJson()
              } catch {
                if (queuedGen !== runtime.sessionGeneration) return
                applyDeferredCommitUi()
                return
              }
              if (queuedGen !== runtime.sessionGeneration) return
              if (
                runtime.mutationEpoch !== cmdEpoch ||
                runtime.recoveryEpoch !== startRecoveryEpoch ||
                get().transactionDepth > 0
              ) {
                applyDeferredCommitUi()
                return
              }
              try {
                const currentMeta = get().displayMeta
                const projected = projectSessionOrThrow(json, currentMeta)
                if (combinedAfterUi || composedUiUndoRedo) {
                  const before = uiChanged && beforeUi ? beforeUi : captureMarkerInOutSnapshot()
                  combinedAfterUi?.()
                  entry.uiCompanion = {
                    before,
                    after: captureMarkerInOutSnapshot(),
                    ...(composedUiUndoRedo ?? {}),
                  }
                }
                runtime.projectionStale = false
                runtime.lastAcceptedDoc = projected
                runtime.lastProjectedRevision = delta.revision
                runtime.projectedAuthoritativeSeq = runtime.authoritativeAppliedSeq
                set({
                  revision: delta.revision,
                  lastCommittedDoc: projected,
                  displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
                })
              } catch {
                applyDeferredCommitUi()
              }
            } else {
              applyDeferredCommitUi()
            }
          })
          reprojectWhenSettled()
          return { committed: true, commands }
        }
        void get()
          .dispatchCommand(
            finalCmd,
            command,
            resolvedMedia,
            undefined,
            hasSeed ? seed : undefined,
            combinedAfterUi,
            uiChanged ? beforeUi : undefined,
            composedUiUndoRedo,
            true,
          )
          .catch(handleTxRefusal)
        reprojectWhenSettled()
        return { committed: true, commands }
      }

      if (beforeUi) {
        const afterUi = captureMarkerInOutSnapshot()
        const markersChanged = !sameMarkerInOut(beforeUi, afterUi)
        if (markersChanged || composedUiUndoRedo) {
          pushHistoryEntry({
            command,
            timestamp: Date.now(),
            uiOnly: {
              before: beforeUi,
              after: afterUi,
              ...(composedUiUndoRedo
                ? {
                    undo: () => {
                      if (markersChanged) applyMarkerInOutSnapshot(beforeUi)
                      composedUiUndoRedo.undo()
                    },
                    redo: () => {
                      if (markersChanged) applyMarkerInOutSnapshot(afterUi)
                      composedUiUndoRedo.redo()
                    },
                  }
                : {}),
            },
          })
          set({ displayMeta: mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta()) })
          reprojectWhenSettled()
          return { committed: true, commands }
        }
      }
      reprojectWhenSettled()
      return { committed: false, commands }
    },

    rollbackTransaction: () => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) {
        const startDoc = runtime.transactionStartDoc
        const startMeta = runtime.transactionStartMeta
        const uiUndoRedoPairs = [...runtime.transactionUiUndoRedo]
        resetRuntimeTransactionBuffers(runtime)
        for (let i = uiUndoRedoPairs.length - 1; i >= 0; i -= 1) {
          uiUndoRedoPairs[i]!.undo()
        }
        if (startDoc) {
          projectSessionJsonToStores(JSON.stringify(startDoc), startMeta ?? get().displayMeta)
        }
        reprojectWhenSettled()
      }
    },

    cancelTransaction: () => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) {
        resetRuntimeTransactionBuffers(runtime)
        reprojectWhenSettled()
      }
    },

    flush: async () => {
      let pending: Promise<void>
      do {
        pending = runtime.dispatchChain
        await pending
      } while (runtime.dispatchChain !== pending)
    },

  }
})

registerSessionContextSync((compositionId) => {
  useSessionStore.getState().setActiveContext(compositionId)
})

/** Monotonic counter bumped whenever any session mutation, undo, redo, or recovery begins. */
export function getSessionMutationEpoch(): number {
  return runtime.mutationEpoch
}

/** Monotonic counter bumped whenever a session is opened or reset for a project lifecycle change. */
export function getSessionGeneration(): number {
  return runtime.sessionGeneration
}

/** True when the UI stores have not yet re-projected the latest authoritative Rust session state. */
export function isTimelineProjectionStale(): boolean {
  return runtime.projectionStale
}

/**
 * Waits for every queued session command and stale re-projection to settle before saving or
 * exporting. Rejects with `TimelineTransactionActiveError` while an interactive transaction is
 * open, or `TimelineSessionUnsettledError` if the engine projection could not be reconciled.
 */
export async function settleTimelineSnapshot(): Promise<void> {
  const finishMessage = () =>
    i18n.t('editor.autoSave.finishCurrentEdit', {
      defaultValue: 'Finish the current edit before saving or exporting.',
    })
  const store = useSessionStore.getState()
  if (store.transactionDepth > 0) {
    throw new TimelineTransactionActiveError(finishMessage())
  }
  await store.flush()
  if (useSessionStore.getState().transactionDepth > 0) {
    throw new TimelineTransactionActiveError(finishMessage())
  }
  if (runtime.projectionStale) {
    await reprojectStaleSession()
  }
  if (runtime.projectionStale) {
    throw new TimelineSessionUnsettledError(
      i18n.t('editor.autoSave.timelineOutOfSync', {
        defaultValue: 'The timeline is still syncing with the engine. Try again in a moment.',
      }),
    )
  }
}
