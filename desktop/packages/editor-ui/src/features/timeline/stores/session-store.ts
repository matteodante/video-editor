import { create } from 'zustand'
import {
  classifySessionError,
  isRevisionConflictError,
  isTransportSessionError,
  type EditorCommand,
  type SessionBridge,
  type SessionDelta,
} from '@editor/host-bridge'
import {
  registerBeforeNavigationAbort,
  registerSessionContextSync,
} from './composition-navigation-store'
import { useEditorStore } from '@/shared/state/editor'
import { changeEditedTarget } from '@/shared/ui/property-controls/pending-drafts'
import type { TimelineCommand } from './commands/types'
import { formatTimelineCommandLabel } from './commands/labels'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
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
  type SessionStore,
  type SubmitTypedCommandOptions,
} from './session-store-types'
import {
  activeCompositionArg,
  applyMarkerInOutSnapshot,
  captureMarkerInOutSnapshot,
  captureInsertProjectionGuard,
  shouldDropAfterRefusal,
  getSessionBridge,
  mergeDisplayMeta,
  needsUiCompanionForCommand,
  packTypedCommand,
  markProjectionCurrent,
  projectSessionOrThrow,
  resolveBaseRevisionWithGuard,
  sameMarkerInOut,
  seedDisplayMeta,
  syncEntriesToEngineDepth,
} from './session-store-helpers'
import { createSessionLifecycleActions } from './session-store-lifecycle'
import { createSessionHistoryActions } from './session-store-history'
import { createSessionTransactionActions } from './session-store-transactions'
import { capturePlayheadShorteningBaseline, clampPlayheadAfterShortening } from './playhead-clamp'

export {
  ROOT_HISTORY_CONTEXT,
  TimelineSessionUnsettledError,
  TimelineTransactionActiveError,
  isPostCommitSessionError,
  type DisplayMetaSeed,
  type SessionTransactionHandle,
  type SessionTransactionKind,
  type SubmitTypedCommandOptions,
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
    markProjectionCurrent(runtime)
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
  const transactions = createSessionTransactionActions(actionCtx, {
    pushHistoryEntry,
    pushLabelEntry,
    dropHistoryEntry,
    reprojectWhenSettled,
    reopenRefusedSession,
    tryResyncSessionFromEngine,
  })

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
    ...transactions,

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
      const playheadBaseline = capturePlayheadShorteningBaseline()
      const result = (options?.optimisticApply ? options.optimisticApply() : undefined) as T
      clampPlayheadAfterShortening(playheadBaseline)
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
        const queuedAtRefusalEpoch = runtime.rollbackPending ? null : runtime.refusalEpoch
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
            if (shouldDropAfterRefusal(runtime, queuedAtRefusalEpoch, finalCmd, get().activeContextKey)) {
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
            runtime.rollbackPending = true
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
              markProjectionCurrent(runtime)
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
      const queuedAtRefusalEpoch = runtime.rollbackPending ? null : runtime.refusalEpoch
      const tracksAuthoritative = !hasOptimisticMutation
      const insertGuard = captureInsertProjectionGuard(runtime, command, baseRevision)
      if (tracksAuthoritative) runtime.pendingAuthoritativeCommands += 1
      return enqueueBridgeTask(async () => {
        try {
        if (queuedGen !== runtime.sessionGeneration) return null
        if (shouldDropAfterRefusal(runtime, queuedAtRefusalEpoch, command, get().activeContextKey)) {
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
          if (hasOptimisticMutation) runtime.rollbackPending = true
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
            const preProjBaseline = capturePlayheadShorteningBaseline()
            const projected = projectSessionOrThrow(json, currentMeta)
            clampPlayheadAfterShortening(preProjBaseline)
            if (afterCommitUi || uiCompanionUndoRedo) {
              const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
              afterCommitUi?.()
              entry.uiCompanion = {
                before,
                after: captureMarkerInOutSnapshot(),
                ...(uiCompanionUndoRedo ?? {}),
              }
            }
            markProjectionCurrent(runtime)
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

    flush: async () => {
      let pending: Promise<void>
      do {
        pending = runtime.dispatchChain
        await pending
      } while (runtime.dispatchChain !== pending)
    },

  }
})

registerBeforeNavigationAbort(() => {
  changeEditedTarget()
  useSessionStore.getState().abortInteractiveTransactions('context-switch')
})
registerSessionContextSync((compositionId) => useSessionStore.getState().setActiveContext(compositionId))

let lastObservedWorkspace = useEditorStore.getState().workspace
useEditorStore.subscribe((state) => {
  if (state.workspace === lastObservedWorkspace) return
  lastObservedWorkspace = state.workspace
  useSessionStore.getState().abortInteractiveTransactions('workspace-switch')
})

export const getSessionMutationEpoch = (): number => runtime.mutationEpoch
export const getSessionGeneration = (): number => runtime.sessionGeneration
export const isTimelineProjectionStale = (): boolean => runtime.projectionStale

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
