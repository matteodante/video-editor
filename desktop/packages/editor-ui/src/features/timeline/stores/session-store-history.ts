import {
  classifySessionError,
  isTransportSessionError,
  type SessionBridge,
  type SessionDelta,
} from '@editor/host-bridge'
import type { TimelineCommand } from './commands/types'
import { formatTimelineCommandLabel } from './commands/labels'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { storePendingDrafts } from '@/shared/ui/property-controls/pending-drafts'
import { emitUiSound } from '@/shared/ui/ui-sound'
import { captureUiDisplayMeta } from './session-projection'
import { invalidateSessionEvaluations } from '../deps/keyframes'
import {
  MAX_UNDO_HISTORY,
  historyContextKey,
  resetRuntimeTransactionBuffers,
  type SessionActionContext,
  type SessionHistoryEntry,
  type SessionStoreActions,
} from './session-store-types'
import {
  activeCompositionArg,
  applyMarkerInOutSnapshot,
  getSessionBridge,
  mergeDisplayMeta,
  markProjectionCurrent,
  projectSessionOrThrow,
  tryProjectDeltaPatchToStores,
} from './session-store-helpers'
import {
  capturePlayheadShorteningBaseline,
  clampPlayheadAfterShortening,
} from './playhead-clamp'

interface SessionHistoryBundle {
  readonly pushHistoryEntry: (entry: SessionHistoryEntry) => void
  readonly pushLabelEntry: (command: TimelineCommand) => SessionHistoryEntry
  readonly dropHistoryEntry: (
    entry: SessionHistoryEntry,
    redo?: { cleared: SessionHistoryEntry[]; left: SessionHistoryEntry[] },
  ) => void
  readonly actions: Pick<
    SessionStoreActions,
    | 'undo'
    | 'redo'
    | 'setActiveContext'
    | 'removeContext'
    | 'clearHistory'
    | 'getLastCommandType'
    | 'getUndoLabel'
    | 'getRedoLabel'
    | 'getHistoryEntries'
  >
}

function isEmptyHistoryStackError(err: { kind?: string; message?: string }): boolean {
  if (err.kind !== 'engine_refusal' || typeof err.message !== 'string') return false
  return err.message.includes('emptyStack') || err.message.includes('nothing to undo or redo')
}

export function createSessionHistoryActions(
  ctx: SessionActionContext,
  tryResyncSessionFromEngine: (
    bridge: SessionBridge,
    options?: { syncDepth?: boolean },
  ) => Promise<number | null>,
): SessionHistoryBundle {
  const { runtime, set, get, enqueueBridgeTask } = ctx

  /** The steps that were the first change since the last save, with the version they made. */
  const firstChanges = new WeakMap<SessionHistoryEntry, number>()

  /** Every step of the history is a change to save, whoever sent it. */
  const pushHistoryEntry = (entry: SessionHistoryEntry) => {
    entry.editSeq = ++runtime.nextEditSeq
    const { isDirty, markDirty } = useTimelineSettingsStore.getState()
    markDirty()
    if (!isDirty) firstChanges.set(entry, useTimelineSettingsStore.getState().dirtyVersion)
    set((state) => {
      const undoEntries = [...state.undoEntries, entry].slice(-MAX_UNDO_HISTORY)
      return {
        undoEntries,
        redoEntries: [],
        undoDepth: undoEntries.length,
        redoDepth: 0,
        canUndo: undoEntries.length > 0,
        canRedo: false,
        lastCommandType: entry.command.type,
        undoLabel: formatTimelineCommandLabel(entry.command),
        redoLabel: null,
      }
    })
  }

  const pushLabelEntry = (command: TimelineCommand): SessionHistoryEntry => {
    const entry = { command, timestamp: Date.now() }
    pushHistoryEntry(entry)
    return entry
  }

  /**
   * Removes the entry of a command the session rejected. `redo` names the redo entries its push
   * cleared and the (empty) list the push left; they come back while the entry is still the latest
   * undo step and the redo list is still the one the push left, so nothing else changed history.
   */
  const dropHistoryEntry = (
    entry: SessionHistoryEntry,
    redo?: { cleared: SessionHistoryEntry[]; left: SessionHistoryEntry[] },
  ) => {
    runtime.refusedUndoEntries.add(entry)
    const settings = useTimelineSettingsStore.getState()
    if (firstChanges.get(entry) === settings.dirtyVersion) settings.setIsDirty(false)
    const matchesLeft = (list: SessionHistoryEntry[]) =>
      redo !== undefined &&
      list.length === redo.left.length &&
      redo.left.every((item, idx) => list[idx] === item)
    const matchesLeftPlusEntry = (list: SessionHistoryEntry[]) =>
      redo !== undefined &&
      list.length === redo.left.length + 1 &&
      list[list.length - 1] === entry &&
      redo.left.every((item, idx) => list[idx] === item)
    set((state) => {
      if (state.undoEntries.includes(entry)) {
        const restoresRedo =
          redo !== undefined &&
          state.undoEntries[state.undoEntries.length - 1] === entry &&
          matchesLeft(state.redoEntries)
        const undoEntries = state.undoEntries.filter((candidate) => candidate !== entry)
        const top = undoEntries[undoEntries.length - 1]
        const redoEntries = restoresRedo ? redo.cleared : state.redoEntries
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          undoEntries,
          undoDepth: undoEntries.length,
          canUndo: undoEntries.length > 0,
          lastCommandType: top?.command.type ?? null,
          undoLabel: top ? formatTimelineCommandLabel(top.command) : null,
          ...(restoresRedo
            ? {
                redoEntries,
                redoDepth: redoEntries.length,
                canRedo: redoEntries.length > 0,
                redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
              }
            : {}),
        }
      }
      if (state.redoEntries.includes(entry)) {
        const restoresRedo = redo !== undefined && matchesLeftPlusEntry(state.redoEntries)
        const redoEntries = restoresRedo
          ? redo.cleared
          : state.redoEntries.filter((candidate) => candidate !== entry)
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          redoEntries,
          redoDepth: redoEntries.length,
          canRedo: redoEntries.length > 0,
          redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
        }
      }
      for (const [ctxKey, ctx] of Object.entries(state.historyByContext)) {
        if (!ctx.undoEntries.includes(entry) && !ctx.redoEntries.includes(entry)) continue
        const restoresRedo =
          redo !== undefined &&
          ((ctx.undoEntries[ctx.undoEntries.length - 1] === entry &&
            matchesLeft(ctx.redoEntries)) ||
            matchesLeftPlusEntry(ctx.redoEntries))
        const undoEntries = ctx.undoEntries.filter((candidate) => candidate !== entry)
        const redoEntries = restoresRedo
          ? redo.cleared
          : ctx.redoEntries.filter((candidate) => candidate !== entry)
        return {
          historyByContext: {
            ...state.historyByContext,
            [ctxKey]: { undoEntries, redoEntries },
          },
        }
      }
      return state
    })
  }

  return {
    pushHistoryEntry,
    pushLabelEntry,
    dropHistoryEntry,
    actions: {
    undo: async () => {
      // Undo works on stored steps, so what is being typed must be one first.
      storePendingDrafts()
      const state = get()
      if (state.undoEntries.length === 0 || state.transactionDepth > 0) return

      const popped = state.undoEntries[state.undoEntries.length - 1]!
      const bridge = getSessionBridge()
      if (!popped.uiOnly && bridge && !state.sessionOpen) {
        // No engine session is open (e.g. refused project): resolve cleanly with no rejection.
        return
      }

      const prevStack = {
        undoEntries: state.undoEntries,
        redoEntries: state.redoEntries,
        undoDepth: state.undoDepth,
        redoDepth: state.redoDepth,
        canUndo: state.canUndo,
        canRedo: state.canRedo,
        lastCommandType: state.lastCommandType,
        undoLabel: state.undoLabel,
        redoLabel: state.redoLabel,
      }
      const nextUndo = state.undoEntries.slice(0, -1)
      const nextRedo = [...state.redoEntries, popped]
      set({
        undoEntries: nextUndo,
        redoEntries: nextRedo,
        undoDepth: nextUndo.length,
        redoDepth: nextRedo.length,
        canUndo: nextUndo.length > 0,
        canRedo: nextRedo.length > 0,
        lastCommandType: nextUndo[nextUndo.length - 1]?.command.type ?? null,
        undoLabel: nextUndo.length > 0 ? formatTimelineCommandLabel(nextUndo[nextUndo.length - 1]!.command) : null,
        redoLabel: formatTimelineCommandLabel(popped.command),
      })
      useTimelineSettingsStore.getState().markDirty()
      emitUiSound('select')

      if (popped.uiOnly) {
        if (popped.uiOnly.undo) {
          popped.uiOnly.undo()
        } else {
          applyMarkerInOutSnapshot(popped.uiOnly.before)
        }
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
        return
      }

      if (bridge) {
        const startedContextKey = state.activeContextKey
        const compId = activeCompositionArg(startedContextKey)
        const myEpoch = ++runtime.mutationEpoch
        const queuedGen = runtime.sessionGeneration
        const rollbackUndoStack = () => {
          if (queuedGen !== runtime.sessionGeneration) return
          const cur = get()
          if (
            cur.activeContextKey === startedContextKey &&
            (runtime.mutationEpoch === myEpoch ||
              (cur.undoEntries === nextUndo && cur.redoEntries === nextRedo))
          ) {
            set(prevStack)
            return
          }
          if (cur.activeContextKey !== startedContextKey) {
            const parked = cur.historyByContext[startedContextKey]
            if (parked && parked.undoEntries === nextUndo && parked.redoEntries === nextRedo) {
              set({
                historyByContext: {
                  ...cur.historyByContext,
                  [startedContextKey]: {
                    undoEntries: prevStack.undoEntries,
                    redoEntries: prevStack.redoEntries,
                  },
                },
              })
            }
          }
        }
        runtime.pendingAuthoritativeCommands += 1
        await enqueueBridgeTask(async () => {
          try {
          if (queuedGen !== runtime.sessionGeneration) return
          if (runtime.refusedUndoEntries.has(popped)) {
            // The command this undo targeted was rejected by the engine before undo ran;
            // dropHistoryEntry already evicted it, so do not undo the earlier committed step.
            return
          }
          if (!get().sessionOpen || get().transactionDepth > 0) {
            rollbackUndoStack()
            return
          }
          let delta: SessionDelta
          try {
            delta = await bridge.undo(compId)
          } catch (err) {
            if (queuedGen !== runtime.sessionGeneration) return
            const classified = classifySessionError(err)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
              throw classified
            }
            if (isEmptyHistoryStackError(classified)) {
              await tryResyncSessionFromEngine(bridge, { syncDepth: true })
              return
            }
            rollbackUndoStack()
            throw classified
          }
          if (queuedGen !== runtime.sessionGeneration) return
          runtime.lastAcceptedRevision = delta.revision
          runtime.authoritativeAppliedSeq += 1
          const seqAfterUndo = runtime.authoritativeAppliedSeq
          set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
          if (runtime.mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            return
          }
          const playheadBaseline = capturePlayheadShorteningBaseline()
          const fastUndo = !runtime.projectionStale
            ? tryProjectDeltaPatchToStores(delta, get().displayMeta, runtime.lastAcceptedDoc)
            : null
          if (fastUndo) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
            }
            clampPlayheadAfterShortening(playheadBaseline)
            markProjectionCurrent(runtime)
            runtime.lastAcceptedDoc = fastUndo.doc
            runtime.lastProjectedRevision = delta.revision
            runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqAfterUndo)
            set({
              revision: delta.revision,
              lastCommittedDoc: fastUndo.doc,
              displayMeta: popped.uiCompanion
                ? mergeDisplayMeta(fastUndo.displayMeta, captureUiDisplayMeta())
                : fastUndo.displayMeta,
            })
            return
          }
          let json: string
          try {
            json = await bridge.projectJson()
          } catch (fetchErr) {
            if (queuedGen !== runtime.sessionGeneration) return
            const classified = classifySessionError(fetchErr)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
            } else {
              runtime.projectionStale = true
              runtime.lastAcceptedDoc = null
            }
            throw classified
          }
          if (queuedGen !== runtime.sessionGeneration) return
          if (runtime.mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            return
          }
          try {
            const currentMeta = get().displayMeta
            const projected = projectSessionOrThrow(json, currentMeta)
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
            }
            clampPlayheadAfterShortening(playheadBaseline)
            markProjectionCurrent(runtime)
            runtime.lastAcceptedDoc = projected
            runtime.lastProjectedRevision = delta.revision
            runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqAfterUndo)
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (projErr) {
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            throw projErr
          }
          } finally {
            runtime.pendingAuthoritativeCommands = Math.max(0, runtime.pendingAuthoritativeCommands - 1)
          }
        })
      } else if (popped.uiCompanion) {
        applyMarkerInOutSnapshot(popped.uiCompanion.before)
        popped.uiCompanion.undo?.()
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
      }
    },

    redo: async () => {
      storePendingDrafts()
      const state = get()
      if (state.redoEntries.length === 0 || state.transactionDepth > 0) return

      const popped = state.redoEntries[state.redoEntries.length - 1]!
      const bridge = getSessionBridge()
      if (!popped.uiOnly && bridge && !state.sessionOpen) {
        // No engine session is open (e.g. refused project): resolve cleanly with no rejection.
        return
      }

      const prevStack = {
        undoEntries: state.undoEntries,
        redoEntries: state.redoEntries,
        undoDepth: state.undoDepth,
        redoDepth: state.redoDepth,
        canUndo: state.canUndo,
        canRedo: state.canRedo,
        lastCommandType: state.lastCommandType,
        undoLabel: state.undoLabel,
        redoLabel: state.redoLabel,
      }
      const nextRedo = state.redoEntries.slice(0, -1)
      popped.editSeq = ++runtime.nextEditSeq
      popped.timestamp = Date.now()
      const nextUndo = [...state.undoEntries, popped].slice(-MAX_UNDO_HISTORY)
      set({
        undoEntries: nextUndo,
        redoEntries: nextRedo,
        undoDepth: nextUndo.length,
        redoDepth: nextRedo.length,
        canUndo: nextUndo.length > 0,
        canRedo: nextRedo.length > 0,
        lastCommandType: popped.command.type,
        undoLabel: formatTimelineCommandLabel(popped.command),
        redoLabel: nextRedo.length > 0 ? formatTimelineCommandLabel(nextRedo[nextRedo.length - 1]!.command) : null,
      })
      useTimelineSettingsStore.getState().markDirty()
      emitUiSound('select')

      if (popped.uiOnly) {
        if (popped.uiOnly.redo) {
          popped.uiOnly.redo()
        } else {
          applyMarkerInOutSnapshot(popped.uiOnly.after)
        }
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
        return
      }

      if (bridge) {
        const startedContextKey = state.activeContextKey
        const compId = activeCompositionArg(startedContextKey)
        const myEpoch = ++runtime.mutationEpoch
        const queuedGen = runtime.sessionGeneration
        const rollbackRedoStack = () => {
          if (queuedGen !== runtime.sessionGeneration) return
          const cur = get()
          if (
            cur.activeContextKey === startedContextKey &&
            (runtime.mutationEpoch === myEpoch ||
              (cur.undoEntries === nextUndo && cur.redoEntries === nextRedo))
          ) {
            set(prevStack)
            return
          }
          if (cur.activeContextKey !== startedContextKey) {
            const parked = cur.historyByContext[startedContextKey]
            if (parked && parked.undoEntries === nextUndo && parked.redoEntries === nextRedo) {
              set({
                historyByContext: {
                  ...cur.historyByContext,
                  [startedContextKey]: {
                    undoEntries: prevStack.undoEntries,
                    redoEntries: prevStack.redoEntries,
                  },
                },
              })
            }
          }
        }
        runtime.pendingAuthoritativeCommands += 1
        await enqueueBridgeTask(async () => {
          try {
          if (queuedGen !== runtime.sessionGeneration) return
          if (runtime.refusedUndoEntries.has(popped)) {
            // The command this redo targeted was rejected by the engine; do not call bridge.redo.
            return
          }
          if (!get().sessionOpen || get().transactionDepth > 0) {
            rollbackRedoStack()
            return
          }
          let delta: SessionDelta
          try {
            delta = await bridge.redo(compId)
          } catch (err) {
            if (queuedGen !== runtime.sessionGeneration) return
            const classified = classifySessionError(err)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
              throw classified
            }
            if (isEmptyHistoryStackError(classified)) {
              await tryResyncSessionFromEngine(bridge, { syncDepth: true })
              return
            }
            rollbackRedoStack()
            throw classified
          }
          if (queuedGen !== runtime.sessionGeneration) return
          runtime.lastAcceptedRevision = delta.revision
          runtime.authoritativeAppliedSeq += 1
          const seqAfterRedo = runtime.authoritativeAppliedSeq
          set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
          if (runtime.mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            return
          }
          const playheadBaseline = capturePlayheadShorteningBaseline()
          const fastRedo = !runtime.projectionStale
            ? tryProjectDeltaPatchToStores(delta, get().displayMeta, runtime.lastAcceptedDoc)
            : null
          if (fastRedo) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
            }
            clampPlayheadAfterShortening(playheadBaseline)
            markProjectionCurrent(runtime)
            runtime.lastAcceptedDoc = fastRedo.doc
            runtime.lastProjectedRevision = delta.revision
            runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqAfterRedo)
            set({
              revision: delta.revision,
              lastCommittedDoc: fastRedo.doc,
              displayMeta: popped.uiCompanion
                ? mergeDisplayMeta(fastRedo.displayMeta, captureUiDisplayMeta())
                : fastRedo.displayMeta,
            })
            return
          }
          let json: string
          try {
            json = await bridge.projectJson()
          } catch (fetchErr) {
            if (queuedGen !== runtime.sessionGeneration) return
            const classified = classifySessionError(fetchErr)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
            } else {
              runtime.projectionStale = true
              runtime.lastAcceptedDoc = null
            }
            throw classified
          }
          if (queuedGen !== runtime.sessionGeneration) return
          if (runtime.mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            return
          }
          try {
            const currentMeta = get().displayMeta
            const projected = projectSessionOrThrow(json, currentMeta)
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
            }
            clampPlayheadAfterShortening(playheadBaseline)
            markProjectionCurrent(runtime)
            runtime.lastAcceptedDoc = projected
            runtime.lastProjectedRevision = delta.revision
            runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqAfterRedo)
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (projErr) {
            runtime.projectionStale = true
            runtime.lastAcceptedDoc = null
            throw projErr
          }
          } finally {
            runtime.pendingAuthoritativeCommands = Math.max(0, runtime.pendingAuthoritativeCommands - 1)
          }
        })
      } else if (popped.uiCompanion) {
        applyMarkerInOutSnapshot(popped.uiCompanion.after)
        popped.uiCompanion.redo?.()
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
      }
    },

    setActiveContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) return
      get().abortInteractiveTransactions('context-switch')
      const refreshed = get()
      runtime.mutationEpoch += 1
      invalidateSessionEvaluations()
      const incoming = refreshed.historyByContext[key] ?? { undoEntries: [], redoEntries: [] }
      const { [key]: _ignored, ...others } = refreshed.historyByContext
      const topUndo = incoming.undoEntries[incoming.undoEntries.length - 1]
      const topRedo = incoming.redoEntries[incoming.redoEntries.length - 1]
      set({
        historyByContext: {
          ...others,
          [refreshed.activeContextKey]: {
            undoEntries: refreshed.undoEntries,
            redoEntries: refreshed.redoEntries,
          },
        },
        activeContextKey: key,
        undoEntries: incoming.undoEntries,
        redoEntries: incoming.redoEntries,
        undoDepth: incoming.undoEntries.length,
        redoDepth: incoming.redoEntries.length,
        canUndo: incoming.undoEntries.length > 0,
        canRedo: incoming.redoEntries.length > 0,
        lastCommandType: topUndo?.command.type ?? null,
        undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
        redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
      })
    },

    removeContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) {
        set({
          undoEntries: [],
          redoEntries: [],
          undoDepth: 0,
          redoDepth: 0,
          canUndo: false,
          canRedo: false,
          lastCommandType: null,
          undoLabel: null,
          redoLabel: null,
        })
        return
      }
      if (!(key in state.historyByContext)) return
      const { [key]: _removed, ...others } = state.historyByContext
      set({ historyByContext: others })
    },

    clearHistory: () => {
      runtime.activeTransactions.clear()
      resetRuntimeTransactionBuffers(runtime)
      set({
        undoEntries: [],
        redoEntries: [],
        undoDepth: 0,
        redoDepth: 0,
        canUndo: false,
        canRedo: false,
        lastCommandType: null,
        undoLabel: null,
        redoLabel: null,
        historyByContext: {},
        transactionDepth: 0,
      })
    },

    getLastCommandType: () => get().lastCommandType,
    getUndoLabel: () => get().undoLabel,
    getRedoLabel: () => get().redoLabel,
    getHistoryEntries: () => {
      const state = get()
      const parked = Object.values(state.historyByContext).flatMap((ctx) => ctx.undoEntries)
      return [...state.undoEntries, ...parked]
    },

    },
  }
}
