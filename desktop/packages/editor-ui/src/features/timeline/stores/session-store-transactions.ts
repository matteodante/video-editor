import {
  classifySessionError,
  isRevisionConflictError,
  isTransportSessionError,
  type SessionBridge,
  type SessionDelta,
} from '@editor/host-bridge'
import type { TimelineCommand } from './commands/types'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
} from './session-projection'
import { notifyRefusedChange } from './session-refusal'
import {
  capturePlayheadShorteningBaseline,
  clampPlayheadAfterShortening,
} from './playhead-clamp'
import {
  isPostCommitSessionError,
  resetRuntimeTransactionBuffers,
  type SessionActionContext,
  type SessionHistoryEntry,
  type SessionStoreActions,
  type SessionTransactionHandle,
  type SessionTransactionKind,
} from './session-store-types'
import {
  activeCompositionArg,
  applyMarkerInOutSnapshot,
  captureInsertProjectionGuard,
  captureMarkerInOutSnapshot,
  shouldDropAfterRefusal,
  composeUiUndoRedo,
  getSessionBridge,
  mergeDisplayMeta,
  packTypedCommand,
  markProjectionCurrent,
  projectSessionOrThrow,
  resolveBaseRevisionWithGuard,
  sameMarkerInOut,
  seedDisplayMeta,
} from './session-store-helpers'

interface SessionTransactionDeps {
  readonly pushHistoryEntry: (entry: SessionHistoryEntry) => void
  readonly pushLabelEntry: (command: TimelineCommand) => SessionHistoryEntry
  readonly dropHistoryEntry: (
    entry: SessionHistoryEntry,
    redo?: { cleared: SessionHistoryEntry[]; left: SessionHistoryEntry[] },
  ) => void
  readonly reprojectWhenSettled: () => void
  readonly reopenRefusedSession: (bridge: SessionBridge, doc: CanonicalProjectDoc) => Promise<void>
  readonly tryResyncSessionFromEngine: (
    bridge: SessionBridge,
    options?: { syncDepth?: boolean },
  ) => Promise<number | null>
}

export function createSessionTransactionActions(
  ctx: SessionActionContext,
  deps: SessionTransactionDeps,
): Pick<
  SessionStoreActions,
  'openTransaction' | 'runInTransaction' | 'abortInteractiveTransactions'
> {
  const { runtime, set, get, enqueueBridgeTask } = ctx
  const {
    pushHistoryEntry,
    pushLabelEntry,
    dropHistoryEntry,
    reprojectWhenSettled,
    reopenRefusedSession,
    tryResyncSessionFromEngine,
  } = deps

  const rollbackOuterTransaction = () => {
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

  const commitOuterTransaction = (
    command: TimelineCommand,
  ): { committed: boolean; commands: TimelineCommand[] } => {
    const beforeUi = runtime.transactionStartUi ?? undefined
    const startPlayhead = runtime.transactionStartPlayhead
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
        afterUis.length > 0 || uiChanged || startPlayhead !== null
          ? () => {
              if (uiChanged) applyMarkerInOutSnapshot(afterUi)
              for (const fn of afterUis) fn()
              clampPlayheadAfterShortening(startPlayhead)
            }
          : undefined
      clampPlayheadAfterShortening(startPlayhead)
      const mergedMeta = mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta())
      const optimisticDoc = buildCanonicalProjectSnapshot()
      set({
        displayMeta: hasSeed ? seedDisplayMeta(mergedMeta, seed) : mergedMeta,
        ...(optimisticDoc ? { lastCommittedDoc: optimisticDoc } : {}),
      })
      const activeComp = activeCompositionArg(get().activeContextKey)
      const finalCmd = packTypedCommand(typedCommands, activeComp, crossScope)
      const resolvedMedia = hasMedia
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
        const queuedAtRefusalEpoch = runtime.rollbackPending ? null : runtime.refusalEpoch
        const insertGuard = captureInsertProjectionGuard(runtime, finalCmd)
        void enqueueBridgeTask(async () => {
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
              handleTxRefusal(classified)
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
              markProjectionCurrent(runtime)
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
  }

  const openTransaction = (
    owner: string,
    options?: { kind?: SessionTransactionKind },
  ): SessionTransactionHandle => {
    const kind: SessionTransactionKind = options?.kind ?? 'interactive'
    if (kind === 'interactive') {
      const staleIds: number[] = []
      for (const entry of runtime.activeTransactions.values()) {
        if (entry.kind === 'interactive' && entry.owner === owner) staleIds.push(entry.id)
      }
      if (staleIds.length > 0) {
        console.warn(
          `[useSessionStore] Auto-rolling back ${staleIds.length} stale interactive transaction(s) for owner "${owner}"`,
        )
        for (const staleId of staleIds) runtime.activeTransactions.delete(staleId)
        set({ transactionDepth: runtime.activeTransactions.size })
        if (runtime.activeTransactions.size === 0) rollbackOuterTransaction()
      }
    }

    if (runtime.activeTransactions.size === 0) {
      runtime.mutationEpoch += 1
      resetRuntimeTransactionBuffers(runtime)
      runtime.transactionStartDoc = get().lastCommittedDoc ?? buildCanonicalProjectSnapshot()
      runtime.transactionStartMeta = captureUiDisplayMeta()
      runtime.transactionStartUi = captureMarkerInOutSnapshot()
      runtime.transactionStartPlayhead = capturePlayheadShorteningBaseline()
    }

    const id = runtime.nextTransactionId++
    runtime.activeTransactions.set(id, { id, owner, kind })
    set({ transactionDepth: runtime.activeTransactions.size })

    return {
      id,
      owner,
      kind,
      isActive: () => runtime.activeTransactions.has(id),
      commit: (command) => {
        if (!runtime.activeTransactions.has(id)) return { committed: false, commands: [] }
        runtime.activeTransactions.delete(id)
        const nextDepth = runtime.activeTransactions.size
        set({ transactionDepth: nextDepth })
        if (nextDepth > 0) return { committed: false, commands: [] }
        return commitOuterTransaction(command)
      },
      rollback: () => {
        if (!runtime.activeTransactions.has(id)) return
        runtime.activeTransactions.delete(id)
        const nextDepth = runtime.activeTransactions.size
        set({ transactionDepth: nextDepth })
        if (nextDepth === 0) rollbackOuterTransaction()
      },
      cancel: () => {
        if (!runtime.activeTransactions.has(id)) return
        runtime.activeTransactions.delete(id)
        const nextDepth = runtime.activeTransactions.size
        set({ transactionDepth: nextDepth })
        if (nextDepth === 0) {
          resetRuntimeTransactionBuffers(runtime)
          reprojectWhenSettled()
        }
      },
    }
  }

  return {
    openTransaction,

    runInTransaction: <T>(owner: string, command: TimelineCommand, fn: () => T): T => {
      const tx = openTransaction(owner, { kind: 'sync' })
      try {
        const result = fn()
        tx.commit(command)
        return result
      } catch (err) {
        tx.rollback()
        throw err
      }
    },

    abortInteractiveTransactions: (reason) => {
      const leakedOwners: string[] = []
      const leakedIds: number[] = []
      for (const entry of runtime.activeTransactions.values()) {
        if (entry.kind === 'interactive') {
          leakedIds.push(entry.id)
          leakedOwners.push(entry.owner)
        }
      }
      if (leakedIds.length === 0) return 0
      console.warn(
        `[useSessionStore] Aborting ${leakedIds.length} leaked interactive transaction(s) on ${reason}: ${leakedOwners.join(', ')}`,
      )
      for (const id of leakedIds) runtime.activeTransactions.delete(id)
      const nextDepth = runtime.activeTransactions.size
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) rollbackOuterTransaction()
      return leakedIds.length
    },
  }
}
