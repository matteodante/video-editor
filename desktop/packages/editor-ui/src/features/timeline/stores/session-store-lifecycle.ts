import {
  classifySessionError,
  isTransportSessionError,
  type CompositionHistoryDepth,
  type SessionBridge,
} from '@editor/host-bridge'
import { formatTimelineCommandLabel } from './commands/labels'
import { useTimelineSettingsStore } from './timeline-settings-store'
import {
  captureUiDisplayMeta,
  resetRuntimeMediaOverlay,
  type CanonicalProjectDoc,
} from './session-projection'
import { sessionRefusalReason } from './session-refusal'
import { invalidateSessionEvaluations } from '../deps/keyframes'
import {
  ROOT_HISTORY_CONTEXT,
  resetRuntimeTransactionBuffers,
  type DivergentJournalRecovery,
  type SessionActionContext,
  type SessionHistoryEntry,
  type SessionStoreActions,
} from './session-store-types'
import {
  activeCompositionArg,
  deriveConflictJournalPath,
  getSessionBridge,
  mergeDisplayMeta,
  notifyJournalQuarantined,
  notifyPartialJournalRecovered,
  notifySessionRecoveryEvent,
  markProjectionCurrent,
  projectSessionOrThrow,
  reconcileContextHistories,
  syncEntriesToEngineDepth,
  trimEntriesToEngineDepth,
} from './session-store-helpers'

interface SessionLifecycleBundle {
  readonly tryResyncSessionFromEngine: (
    bridge: SessionBridge,
    options?: { syncDepth?: boolean },
  ) => Promise<number | null>
  readonly openSession: (
    bridge: SessionBridge,
    doc: CanonicalProjectDoc,
    journalPath: string,
    media: Record<string, string> | undefined,
  ) => Promise<number>
  readonly reopenRefusedSession: (
    bridge: SessionBridge,
    doc: CanonicalProjectDoc,
  ) => Promise<void>
  readonly actions: Pick<
    SessionStoreActions,
    | 'markSessionOpened'
    | 'onSessionDelta'
    | 'onSessionRecovered'
    | 'saveSession'
    | 'setItemExtensionOverlay'
    | 'setJournalPath'
    | 'openSessionForProject'
    | 'checkJournalForProject'
    | 'recoverPendingJournal'
    | 'discardPendingJournal'
    | 'extractDivergentJournalSnapshot'
    | 'discardDivergentJournal'
    | 'dismissDivergentJournal'
    | 'resetSession'
    | 'discardJournalOnReset'
  >
}

export function createSessionLifecycleActions(ctx: SessionActionContext): SessionLifecycleBundle {
  const { runtime, set, get, enqueueBridgeTask, ensureRecoveryListener } = ctx

  /**
   * Reconciles UI stores, revision, and undo/redo depths from the engine after a transport
   * timeout or worker exit, without marking the project refused or dropping applied undo steps.
   * Returns the engine revision when resync succeeded, or `null` if the engine is unreachable.
   */
  const tryResyncSessionFromEngine = async (
    bridge: SessionBridge,
    options?: { syncDepth?: boolean },
  ): Promise<number | null> => {
    const startGen = runtime.sessionGeneration
    const seqBeforeFetch = runtime.authoritativeAppliedSeq
    try {
      const compId = activeCompositionArg(get().activeContextKey)
      let revision: number
      let projectJson: string
      let undoDepth: number | null = null
      let redoDepth: number | null = null
      if (bridge.snapshot) {
        const snap = await bridge.snapshot(compId)
        revision = snap.revision
        projectJson = snap.projectJson
        undoDepth = snap.undoDepth
        redoDepth = snap.redoDepth
      } else {
        const [json, rev] = await Promise.all([bridge.projectJson(), bridge.revision()])
        revision = rev
        projectJson = json
      }
      if (startGen !== runtime.sessionGeneration) return null
      const currentMeta = get().displayMeta
      let projected: CanonicalProjectDoc | null = null
      try {
        projected = projectSessionOrThrow(projectJson, currentMeta)
        markProjectionCurrent(runtime)
        runtime.lastAcceptedDoc = projected
        runtime.lastProjectedRevision = revision
        runtime.projectedAuthoritativeSeq = Math.max(runtime.projectedAuthoritativeSeq, seqBeforeFetch)
      } catch (projErr) {
        runtime.projectionStale = true
        runtime.lastAcceptedDoc = null
        console.error('[useSessionStore] projection failed during resync:', projErr)
      }
      runtime.lastAcceptedRevision = revision
      const reconcileDepth = options?.syncDepth ? syncEntriesToEngineDepth : trimEntriesToEngineDepth
      set((state) => {
        const undoEntries =
          undoDepth !== null ? reconcileDepth(state.undoEntries, undoDepth) : state.undoEntries
        const redoEntries =
          redoDepth !== null ? reconcileDepth(state.redoEntries, redoDepth) : state.redoEntries
        const topUndo = undoEntries[undoEntries.length - 1]
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          sessionOpen: true,
          sessionRefusal: null,
          revision,
          ...(projected
            ? {
                lastCommittedDoc: projected,
                displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
              }
            : {}),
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
      })
      return revision
    } catch (resyncErr) {
      runtime.projectionStale = true
      console.error('[useSessionStore] resync after transport error failed:', resyncErr)
      return null
    }
  }

  /**
   * Opens the session on `doc`. When the engine refuses, its reason is recorded for the user, with
   * where to open from so the next edit can try again, and the error is rethrown. Transport
   * timeouts and worker exits are never recorded as project refusals; instead the store resyncs
   * from the engine in case the open actually completed.
   */
  const openSession = async (
    bridge: SessionBridge,
    doc: CanonicalProjectDoc,
    journalPath: string,
    media: Record<string, string> | undefined,
  ): Promise<number> => {
    try {
      const rev = await bridge.openWithJournal(JSON.stringify(doc), journalPath, media)
      // An agent's file leaves out what has a default: once the queue is empty, show the engine's reading.
      runtime.projectionStale = true
      runtime.refusedOpen = null
      runtime.lastAcceptedDoc = doc
      runtime.lastAcceptedRevision = rev
      runtime.lastProjectedRevision = rev
      runtime.projectedAuthoritativeSeq = runtime.authoritativeAppliedSeq
      if (get().sessionRefusal !== null) set({ sessionRefusal: null })
      return rev
    } catch (err) {
      const classified = classifySessionError(err)
      if (isTransportSessionError(classified)) {
        const resyncedRev = await tryResyncSessionFromEngine(bridge)
        if (resyncedRev !== null) {
          runtime.refusedOpen = null
          return resyncedRev
        }
        throw classified
      }
      runtime.refusedOpen = { journalPath, media }
      runtime.lastAcceptedRevision = null
      runtime.lastProjectedRevision = null
      set({ sessionOpen: false, sessionRefusal: sessionRefusalReason(classified) })
      throw classified
    }
  }

  /**
   * Opens the refused project again on `doc`, the timeline of the latest edit made without a
   * session. Once it opens, the undo steps of the edits made without it go: the new session cannot
   * undo them. Another refusal only updates the reason.
   */
  const reopenRefusedSession = async (bridge: SessionBridge, doc: CanonicalProjectDoc) => {
    const target = runtime.refusedOpen
    if (!target) return
    const stale = new Set([...get().undoEntries, ...get().redoEntries])
    let rev: number
    try {
      rev = await openSession(bridge, doc, target.journalPath, { ...doc.media, ...target.media })
    } catch {
      return
    }
    const engineFree = (entries: SessionHistoryEntry[]) =>
      entries.filter((entry) => entry.uiOnly !== undefined || !stale.has(entry))
    set((state) => {
      const undoEntries = engineFree(state.undoEntries)
      const redoEntries = engineFree(state.redoEntries)
      const topUndo = undoEntries[undoEntries.length - 1]
      const topRedo = redoEntries[redoEntries.length - 1]
      return {
        sessionOpen: true,
        revision: rev,
        historyByContext: Object.fromEntries(
          Object.entries(state.historyByContext).map(([key, history]) => [
            key,
            {
              undoEntries: history.undoEntries.filter((entry) => entry.uiOnly !== undefined),
              redoEntries: history.redoEntries.filter((entry) => entry.uiOnly !== undefined),
            },
          ]),
        ),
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
    })
  }

  return {
    tryResyncSessionFromEngine,
    openSession,
    reopenRefusedSession,
    actions: {
    markSessionOpened: (doc, revision) => {
      runtime.refusedOpen = null
      runtime.lastAcceptedDoc = doc
      runtime.lastAcceptedRevision = revision
      runtime.lastProjectedRevision = revision
      runtime.projectedAuthoritativeSeq = runtime.authoritativeAppliedSeq
      set((state) => ({
        sessionOpen: true,
        sessionRefusal: null,
        revision: state.sessionOpen ? Math.max(state.revision, revision) : revision,
        lastCommittedDoc: doc,
        displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
      }))
    },

    onSessionDelta: (delta) => {
      set((state) => ({
        revision: Math.max(state.revision, delta.revision),
      }))
    },

    onSessionRecovered: (event) => {
      if (event.recoveryTimedOut) {
        set({ sessionOpen: false })
        notifySessionRecoveryEvent(event)
        return
      }
      const currentMeta = get().displayMeta
      const projected = projectSessionOrThrow(event.projectJson, currentMeta)
      runtime.mutationEpoch += 1
      runtime.recoveryEpoch += 1
      markProjectionCurrent(runtime)
      runtime.lastAcceptedDoc = projected
      runtime.lastAcceptedRevision = event.revision
      runtime.lastProjectedRevision = event.revision
      runtime.projectedAuthoritativeSeq = runtime.authoritativeAppliedSeq
      set((state) => {
        const reconciled = reconcileContextHistories(
          state.activeContextKey,
          state.undoEntries,
          state.redoEntries,
          state.historyByContext,
          event.undoDepth,
          event.redoDepth,
          event.compositionDepths,
        )
        const { undoEntries, redoEntries, historyByContext } = reconciled
        const topUndo = undoEntries[undoEntries.length - 1]
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          sessionOpen: true,
          sessionRefusal: null,
          pendingRecovery: null,
          revision: event.revision,
          lastCommittedDoc: projected,
          displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
          historyByContext,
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
      })
      notifySessionRecoveryEvent(event)
    },

    saveSession: async (destination, uiMetadataJson, expectedBaseRevision) => {
      const bridge = getSessionBridge()
      if (!bridge) return null
      const saveGen = runtime.sessionGeneration
      return enqueueBridgeTask(async () => {
        if (saveGen !== runtime.sessionGeneration || !get().sessionOpen) return null
        let rev: number
        try {
          rev =
            expectedBaseRevision !== undefined
              ? await bridge.saveProject(destination, uiMetadataJson, expectedBaseRevision)
              : await bridge.saveProject(destination, uiMetadataJson)
        } catch (err) {
          throw classifySessionError(err)
        }
        if (saveGen !== runtime.sessionGeneration) return rev
        runtime.lastAcceptedRevision = rev
        if (!runtime.projectionStale) runtime.lastProjectedRevision = rev
        set({ revision: rev })
        return rev
      })
    },

    setItemExtensionOverlay: async (compositionId, itemId, key, valueJson) => {
      const bridge = getSessionBridge()
      if (!bridge?.setItemExtensionOverlay) return
      const overlayGen = runtime.sessionGeneration
      await enqueueBridgeTask(async () => {
        if (overlayGen !== runtime.sessionGeneration || !get().sessionOpen) return
        try {
          await bridge.setItemExtensionOverlay!(compositionId ?? null, itemId, key, valueJson)
        } catch (err) {
          console.warn('[useSessionStore] setItemExtensionOverlay failed:', err)
        }
      })
    },

    setJournalPath: (journalPath) => {
      set({ activeJournalPath: journalPath })
    },

    openSessionForProject: async (projectId, doc, journalPath, media, options) => {
      const openGen = ++runtime.sessionGeneration
      const bridge = getSessionBridge()
      ensureRecoveryListener(bridge)
      const currentMeta = captureUiDisplayMeta()
      if (!bridge) {
        runtime.lastAcceptedDoc = null
        runtime.lastAcceptedRevision = null
        runtime.lastProjectedRevision = null
        markProjectionCurrent(runtime)
        invalidateSessionEvaluations()
        set({
          activeJournalPath: journalPath,
          pendingRecovery: null,
          sessionOpen: false,
          revision: doc.revision ?? 1,
          lastCommittedDoc: doc,
          displayMeta: mergeDisplayMeta(get().displayMeta, currentMeta),
        })
        return null
      }
      // The session left before may still be closing, or removing a journal the person gave up.
      await runtime.dispatchChain
      if (openGen !== runtime.sessionGeneration) return null
      const skipJournalRecovery = options?.skipJournalRecovery === true
      const status = skipJournalRecovery ? null : await bridge.checkJournal(journalPath)
      if (openGen !== runtime.sessionGeneration) return null
      const docRevision = doc.revision ?? 1
      const journalIsStale = Boolean(
        status && status.exists && status.baseRevision > 0 && docRevision > status.baseRevision,
      )
      const hasPending = Boolean(
        status &&
          status.exists &&
          status.recoverable &&
          status.entryCount > 0 &&
          !journalIsStale,
      )
      const divergentJournal: DivergentJournalRecovery | null =
        journalIsStale && status && status.recoverable && status.entryCount > 0
          ? {
              projectId,
              backupPath: deriveConflictJournalPath(journalPath, status.baseRevision),
              baseRevision: status.baseRevision,
              diskRevision: docRevision,
              entryCount: status.entryCount,
              dismissed: false,
              media,
            }
          : !hasPending && status?.divergentBackupPath && (status.divergentEntryCount ?? 0) > 0
            ? {
                projectId,
                backupPath: status.divergentBackupPath,
                baseRevision: status.divergentBaseRevision ?? 0,
                diskRevision: docRevision,
                entryCount: status.divergentEntryCount ?? 0,
                dismissed: false,
                media,
              }
            : null
      runtime.refusedOpen = null
      markProjectionCurrent(runtime)
      runtime.editsWithoutSession = 0
      invalidateSessionEvaluations()
      set({
        activeJournalPath: journalPath,
        pendingRecovery: hasPending && status ? { projectId, journalPath, status, media } : null,
        divergentJournal,
        sessionOpen: false,
        sessionRefusal: null,
        lastCommittedDoc: doc,
        displayMeta: mergeDisplayMeta(get().displayMeta, currentMeta),
      })
      if (hasPending) {
        await enqueueBridgeTask(async () => {
          if (openGen !== runtime.sessionGeneration) return
          runtime.lastAcceptedDoc = null
          runtime.lastAcceptedRevision = null
          runtime.lastProjectedRevision = null
        })
      } else {
        if (
          status &&
          status.exists &&
          (Boolean(status.error) || (status.ignoredTruncatedTail && !journalIsStale))
        ) {
          notifyJournalQuarantined(status.error, journalPath)
        }
        await enqueueBridgeTask(async () => {
          if (openGen !== runtime.sessionGeneration || get().pendingRecovery) return
          runtime.lastAcceptedDoc = null
          runtime.lastAcceptedRevision = null
          runtime.lastProjectedRevision = null
          const rev = await openSession(bridge, doc, journalPath, media ?? doc.media)
          if (openGen !== runtime.sessionGeneration) return
          invalidateSessionEvaluations()
          set((state) => ({
            sessionOpen: true,
            revision: rev,
            lastCommittedDoc: state.sessionOpen && state.lastCommittedDoc ? state.lastCommittedDoc : doc,
            displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
          }))
        })
      }
      return status
    },

    checkJournalForProject: async (projectId, journalPath, media) => {
      const checkGen = runtime.sessionGeneration
      const bridge = getSessionBridge()
      if (!bridge) {
        runtime.lastAcceptedDoc = null
        runtime.lastAcceptedRevision = null
        runtime.lastProjectedRevision = null
        invalidateSessionEvaluations()
        set({ activeJournalPath: journalPath, pendingRecovery: null })
        return null
      }
      const status = await bridge.checkJournal(journalPath)
      if (checkGen !== runtime.sessionGeneration) return null
      const hasPending = status.exists && status.recoverable && status.entryCount > 0
      set({
        activeJournalPath: journalPath,
        pendingRecovery: hasPending ? { projectId, journalPath, status, media } : null,
      })
      if (!hasPending && status.exists && (Boolean(status.error) || status.ignoredTruncatedTail)) {
        notifyJournalQuarantined(status.error, journalPath)
      }
      if (!hasPending && get().sessionOpen && get().lastCommittedDoc) {
        await enqueueBridgeTask(async () => {
          if (checkGen !== runtime.sessionGeneration) return
          const doc = get().lastCommittedDoc
          if (!doc || !get().sessionOpen || get().pendingRecovery) return
          const rev = await bridge.openWithJournal(
            JSON.stringify(doc),
            journalPath,
            media ?? doc.media,
          )
          if (checkGen !== runtime.sessionGeneration) return
          runtime.lastAcceptedDoc = doc
          runtime.lastAcceptedRevision = rev
          runtime.lastProjectedRevision = rev
          set({ revision: rev })
        })
      }
      return status
    },

    recoverPendingJournal: async () => {
      const pending = get().pendingRecovery
      const bridge = getSessionBridge()
      ensureRecoveryListener(bridge)
      if (!pending || !bridge) return null
      const recoverGen = runtime.sessionGeneration
      return enqueueBridgeTask(async () => {
        if (recoverGen !== runtime.sessionGeneration) return null
        const mergedMedia = {
          ...(get().lastCommittedDoc?.media ?? {}),
          ...(pending.media ?? {}),
        }
        const rev = await bridge.recoverJournal(
          pending.journalPath,
          Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
        )
        if (recoverGen !== runtime.sessionGeneration) return null
        const compId = activeCompositionArg(get().activeContextKey)
        let json: string
        let recoveredRevision = rev
        let recoveredUndoDepth = Math.max(0, pending.status.entryCount)
        let recoveredRedoDepth = 0
        let recoveredCompositionDepths:
          | Readonly<Record<string, CompositionHistoryDepth>>
          | undefined
        if (bridge.snapshot) {
          const snap = await bridge.snapshot(compId)
          json = snap.projectJson
          recoveredRevision = Math.max(rev, snap.revision)
          recoveredUndoDepth = snap.undoDepth
          recoveredRedoDepth = snap.redoDepth
          recoveredCompositionDepths = snap.compositionDepths
        } else {
          json = await bridge.projectJson()
        }
        if (recoverGen !== runtime.sessionGeneration) return null
        const currentMeta = get().displayMeta
        const projected = projectSessionOrThrow(json, currentMeta)
        markProjectionCurrent(runtime)
        runtime.lastAcceptedDoc = projected
        runtime.lastAcceptedRevision = recoveredRevision
        runtime.lastProjectedRevision = recoveredRevision
        runtime.projectedAuthoritativeSeq = runtime.authoritativeAppliedSeq
        invalidateSessionEvaluations()
        useTimelineSettingsStore.getState().markDirty()
        set((state) => {
          const isRootActive = state.activeContextKey === ROOT_HISTORY_CONTEXT
          const reconciled =
            isRootActive && recoveredCompositionDepths !== undefined
              ? reconcileContextHistories(
                  state.activeContextKey,
                  state.undoEntries,
                  state.redoEntries,
                  state.historyByContext,
                  recoveredUndoDepth,
                  recoveredRedoDepth,
                  recoveredCompositionDepths,
                )
              : {
                  undoEntries: syncEntriesToEngineDepth(state.undoEntries, recoveredUndoDepth),
                  redoEntries: syncEntriesToEngineDepth(state.redoEntries, recoveredRedoDepth),
                  historyByContext: state.historyByContext,
                }
          const { undoEntries, redoEntries, historyByContext } = reconciled
          const topUndo = undoEntries[undoEntries.length - 1]
          const topRedo = redoEntries[redoEntries.length - 1]
          return {
            pendingRecovery: null,
            sessionOpen: true,
            revision: recoveredRevision,
            lastCommittedDoc: projected,
            displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            historyByContext,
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
        })
        if (pending.status.error || pending.status.ignoredTruncatedTail) {
          notifyPartialJournalRecovered(pending.status.error)
        }
        return recoveredRevision
      })
    },

    discardPendingJournal: async () => {
      const pending = get().pendingRecovery
      const bridge = getSessionBridge()
      if (!pending || !bridge) {
        set({ pendingRecovery: null })
        return
      }
      const discardGen = runtime.sessionGeneration
      await enqueueBridgeTask(async () => {
        if (discardGen !== runtime.sessionGeneration) return
        await bridge.discardJournal(pending.journalPath)
        if (discardGen !== runtime.sessionGeneration) return
        const doc = get().lastCommittedDoc
        if (doc) {
          try {
            const rev = await openSession(bridge, doc, pending.journalPath, pending.media ?? doc.media)
            if (discardGen !== runtime.sessionGeneration) return
            invalidateSessionEvaluations()
            set({ pendingRecovery: null, sessionOpen: true, revision: rev })
          } catch (err) {
            if (discardGen === runtime.sessionGeneration) {
              set({ pendingRecovery: null })
            }
            throw err
          }
          return
        }
        set({ pendingRecovery: null })
      })
    },

    extractDivergentJournalSnapshot: async (expectedProjectId) => {
      const divergent = get().divergentJournal
      const bridge = getSessionBridge()
      if (!divergent || !bridge) return null
      if (expectedProjectId !== undefined && divergent.projectId !== expectedProjectId) {
        return null
      }
      const startGen = runtime.sessionGeneration
      return enqueueBridgeTask(async () => {
        if (startGen !== runtime.sessionGeneration) return null
        const activeJournalPath = get().activeJournalPath
        let backupPath = divergent.backupPath
        if (activeJournalPath) {
          try {
            const latest = await bridge.checkJournal(activeJournalPath)
            if (latest.divergentBackupPath) {
              backupPath = latest.divergentBackupPath
            }
          } catch {
            // Fall back to the recorded backupPath if checkJournal fails.
          }
        }
        if (typeof bridge.recoverJournalSnapshot === 'function') {
          const projectJson = await bridge.recoverJournalSnapshot(backupPath)
          return { projectJson, backupPath }
        }
        // Fallback for mock bridges without stateless recoverJournalSnapshot:
        // capture current live JSON, replay backup, then restore current live session.
        const currentDoc = get().lastCommittedDoc
        const currentJson = get().sessionOpen
          ? await bridge.projectJson()
          : currentDoc
            ? JSON.stringify(currentDoc)
            : null
        const mergedMedia = {
          ...(currentDoc?.media ?? {}),
          ...(divergent.media ?? {}),
        }
        try {
          await bridge.recoverJournal(
            backupPath,
            Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
          )
          const projectJson = await bridge.projectJson()
          return { projectJson, backupPath }
        } finally {
          if (startGen === runtime.sessionGeneration && currentJson && activeJournalPath) {
            const rev = await bridge.openWithJournal(
              currentJson,
              activeJournalPath,
              Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
            )
            runtime.lastAcceptedRevision = rev
            runtime.lastProjectedRevision = rev
          }
        }
      })
    },

    discardDivergentJournal: async (target) => {
      const bridge = getSessionBridge()
      if (target) {
        if (bridge) {
          await enqueueBridgeTask(async () => {
            await bridge.discardJournal(target.backupPath)
          })
        }
        set((state) =>
          state.divergentJournal && state.divergentJournal.projectId === target.projectId
            ? { divergentJournal: null }
            : state,
        )
        return
      }
      const divergent = get().divergentJournal
      if (!divergent || !bridge) {
        set({ divergentJournal: null })
        return
      }
      const targetProjectId = divergent.projectId
      const startGen = runtime.sessionGeneration
      await enqueueBridgeTask(async () => {
        if (startGen !== runtime.sessionGeneration) return
        const activeJournalPath = get().activeJournalPath
        let backupPath = divergent.backupPath
        if (activeJournalPath) {
          try {
            const latest = await bridge.checkJournal(activeJournalPath)
            if (latest.divergentBackupPath) {
              backupPath = latest.divergentBackupPath
            }
          } catch {
            // Fall back to recorded backupPath.
          }
        }
        await bridge.discardJournal(backupPath)
        set((state) =>
          state.divergentJournal?.projectId === targetProjectId
            ? { divergentJournal: null }
            : state,
        )
      })
    },

    dismissDivergentJournal: () => {
      set((state) =>
        state.divergentJournal
          ? { divergentJournal: { ...state.divergentJournal, dismissed: true } }
          : state,
      )
    },

    discardJournalOnReset: () => {
      runtime.discardJournalOnReset = true
    },

    resetSession: () => {
      resetRuntimeMediaOverlay()
      runtime.sessionGeneration += 1
      const bridge = getSessionBridge()
      if (bridge?.closeSession && get().sessionOpen) {
        void enqueueBridgeTask(() => bridge.closeSession!())
      }
      const abandonedJournal = runtime.discardJournalOnReset ? get().activeJournalPath : null
      runtime.discardJournalOnReset = false
      if (bridge && abandonedJournal) {
        void enqueueBridgeTask(() => bridge.discardJournal(abandonedJournal))
      }
      runtime.activeTransactions.clear()
      resetRuntimeTransactionBuffers(runtime)
      markProjectionCurrent(runtime)
      runtime.pendingAuthoritativeCommands = 0
      runtime.projectedAuthoritativeSeq = runtime.authoritativeAppliedSeq
      runtime.refusedOpen = null
      runtime.editsWithoutSession = 0
      runtime.refusalEpoch = 0
      runtime.recoveryEpoch = 0
      runtime.lastAcceptedDoc = null
      runtime.lastAcceptedRevision = null
      runtime.lastProjectedRevision = null
      invalidateSessionEvaluations()
      set({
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
        hasPendingBridgeTasks: runtime.pendingBridgeTasks > 0,
        sessionOpen: false,
        sessionRefusal: null,
        transactionDepth: 0,
        lastCommittedDoc: null,
        displayMeta: null,
      })
    },

    },
  }
}
