import { create } from 'zustand'
import type {
  EditorCommand,
  JournalStatus,
  SessionBridge,
  SessionDelta,
  SessionRecoveredEvent,
} from '@editor/host-bridge'
import type { ProjectMarker, TimelineItem, TimelineTrack } from '@/types/timeline'
import { registerSessionContextSync } from './composition-navigation-store'
import { useMarkersStore, type InOutAutoMark } from './markers-store'
import type { TimelineCommand } from './commands/types'
import { formatTimelineCommandLabel } from './commands/labels'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { emitUiSound } from '@/shared/ui/ui-sound'
import {
  buildCanonicalProjectSnapshot,
  buildMinimalSessionPatch,
  buildTypedEditorCommand,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
  type UiDisplayMeta,
} from './session-projection'
import { notifyRefusedChange, sessionRefusalReason } from './session-refusal'

export const ROOT_HISTORY_CONTEXT = '__root__'

function historyContextKey(compositionId: string | null): string {
  return compositionId ?? ROOT_HISTORY_CONTEXT
}

export interface UiMarkerInOutSnapshot {
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
  autoMark: InOutAutoMark
}

export interface SessionHistoryEntry {
  command: TimelineCommand
  timestamp: number
  uiOnly?: {
    before: UiMarkerInOutSnapshot
    after: UiMarkerInOutSnapshot
  }
}

/**
 * Display metadata for ids a session command is about to create (new items, split halves, new
 * tracks). The session JSON carries no labels, blob URLs, thumbnails, link groups or track kinds,
 * so `dispatchCommand` merges this into `displayMeta` before it projects the command's result.
 */
export interface DisplayMetaSeed {
  tracksById?: Record<string, Partial<TimelineTrack>>
  itemsById?: Record<string, Partial<TimelineItem>>
}

export interface PendingJournalRecovery {
  projectId: string
  journalPath: string
  status: JournalStatus
  media?: Record<string, string>
}

interface ContextHistoryLabels {
  undoEntries: SessionHistoryEntry[]
  redoEntries: SessionHistoryEntry[]
}

interface SessionStoreState {
  revision: number
  canUndo: boolean
  canRedo: boolean
  undoDepth: number
  redoDepth: number
  lastCommandType: string | null
  undoLabel: string | null
  redoLabel: string | null
  activeContextKey: string
  historyByContext: Record<string, ContextHistoryLabels>
  undoEntries: SessionHistoryEntry[]
  redoEntries: SessionHistoryEntry[]
  pendingRecovery: PendingJournalRecovery | null
  activeJournalPath: string | null
  sessionOpen: boolean
  /**
   * The engine's own reason for refusing to open the project, or null. While it is set there is
   * no session, and the latest edit the stores commit tries the open again with its timeline.
   */
  sessionRefusal: string | null
  transactionDepth: number
  lastCommittedDoc: CanonicalProjectDoc | null
  displayMeta: UiDisplayMeta | null
}

interface SessionStoreActions {
  markSessionOpened: (doc: CanonicalProjectDoc, revision: number) => void
  onSessionDelta: (delta: SessionDelta) => void
  onSessionRecovered: (event: SessionRecoveredEvent) => void
  execute: <T>(command: TimelineCommand, action: () => T) => T
  /**
   * Applies one session command as one undo step and re-projects the session JSON. A command the
   * session rejects removes its history entry again and rejects the returned promise.
   */
  dispatchCommand: (
    command: EditorCommand,
    meta?: TimelineCommand,
    media?: Record<string, string>,
    baseRevision?: number,
    seed?: DisplayMetaSeed,
  ) => Promise<SessionDelta | null>
  beginTransaction: () => void
  commitTransaction: (command: TimelineCommand) => { committed: boolean; commands: TimelineCommand[] }
  rollbackTransaction: () => void
  cancelTransaction: () => void
  undo: () => Promise<void>
  redo: () => Promise<void>
  saveSession: (destination: string, uiMetadataJson?: string) => Promise<number | null>
  setJournalPath: (journalPath: string | null) => void
  openSessionForProject: (
    projectId: string,
    doc: CanonicalProjectDoc,
    journalPath: string,
    media?: Record<string, string>,
  ) => Promise<JournalStatus | null>
  checkJournalForProject: (
    projectId: string,
    journalPath: string,
    media?: Record<string, string>,
  ) => Promise<JournalStatus | null>
  recoverPendingJournal: () => Promise<number | null>
  discardPendingJournal: () => Promise<void>
  resetSession: () => void
  setActiveContext: (compositionId: string | null) => void
  removeContext: (compositionId: string) => void
  clearHistory: () => void
  flush: () => Promise<void>
  getLastCommandType: () => string | null
  getUndoLabel: () => string | null
  getRedoLabel: () => string | null
  getHistoryEntries: () => SessionHistoryEntry[]
}

const MAX_UNDO_HISTORY = 500
let dispatchChain: Promise<void> = Promise.resolve()
let mutationEpoch = 0
let undoRedoInFlight = 0
let racedEditDuringUndoRedo = false
let transactionStartDoc: CanonicalProjectDoc | null = null
let transactionStartMeta: UiDisplayMeta | null = null
let transactionStartUi: UiMarkerInOutSnapshot | null = null
let transactionRecordedCommands: TimelineCommand[] = []
let subscribedRecoveryBridge: SessionBridge | null = null
let unsubRecoveryBridge: (() => void) | null = null
/** Bridge tasks queued or running; the task that brings it back to 0 drains the queue. */
let pendingBridgeTasks = 0
/**
 * True while the stores may lag the session: a command was applied but skipped its projection
 * because a newer mutation had started. The task that drains the bridge queue re-projects.
 */
let projectionStale = false
/** Where, and with which media, the project the engine refused opens again; null otherwise. */
let refusedOpen: { journalPath: string; media?: Record<string, string> } | null = null
/** Edits committed without a session; only the latest of them tries the refused open again. */
let editsWithoutSession = 0

function ensureRecoveryListener(bridge: SessionBridge | undefined): void {
  if (!bridge?.onRecovered || subscribedRecoveryBridge === bridge) return
  unsubRecoveryBridge?.()
  subscribedRecoveryBridge = bridge
  unsubRecoveryBridge = bridge.onRecovered((event) => {
    useSessionStore.getState().onSessionRecovered(event)
  })
}

function captureMarkerInOutSnapshot(): UiMarkerInOutSnapshot {
  const m = useMarkersStore.getState()
  return {
    markers: m.markers.map((marker) => ({ ...marker })),
    inPoint: m.inPoint,
    outPoint: m.outPoint,
    autoMark: m.autoMark,
  }
}

function sameMarkerInOut(a: UiMarkerInOutSnapshot, b: UiMarkerInOutSnapshot): boolean {
  return (
    a.inPoint === b.inPoint &&
    a.outPoint === b.outPoint &&
    a.autoMark === b.autoMark &&
    JSON.stringify(a.markers) === JSON.stringify(b.markers)
  )
}

function applyMarkerInOutSnapshot(snap: UiMarkerInOutSnapshot): void {
  const m = useMarkersStore.getState()
  m.setMarkers(snap.markers.map((marker) => ({ ...marker })))
  m.setInOutPoints(snap.inPoint, snap.outPoint, snap.autoMark)
}

function trimEntriesToEngineDepth(
  entries: SessionHistoryEntry[],
  engineDepth: number,
): SessionHistoryEntry[] {
  let remainingEngine = Math.max(0, engineDepth)
  const keptReversed: SessionHistoryEntry[] = []
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i]!
    if (entry.uiOnly) {
      keptReversed.push(entry)
    } else if (remainingEngine > 0) {
      keptReversed.push(entry)
      remainingEngine -= 1
    }
  }
  return keptReversed.reverse()
}

function mergeDisplayMeta(prev: UiDisplayMeta | null, next: UiDisplayMeta): UiDisplayMeta {
  if (!prev) return next
  return {
    ...next,
    tracksById: { ...prev.tracksById, ...next.tracksById },
    itemsById: { ...prev.itemsById, ...next.itemsById },
    compositionsById: { ...prev.compositionsById, ...next.compositionsById },
    separatedVectorPropertiesByItemId: {
      ...(prev.separatedVectorPropertiesByItemId ?? {}),
      ...(next.separatedVectorPropertiesByItemId ?? {}),
    },
  }
}

function seedDisplayMeta(prev: UiDisplayMeta | null, seed: DisplayMetaSeed): UiDisplayMeta {
  const base = prev ?? captureUiDisplayMeta()
  return {
    ...base,
    tracksById: { ...base.tracksById, ...seed.tracksById },
    itemsById: { ...base.itemsById, ...seed.itemsById },
  }
}

function getSessionBridge(): SessionBridge | undefined {
  return typeof window !== 'undefined' ? window.editorHost?.session : undefined
}

function activeCompositionArg(activeContextKey: string): string | undefined {
  return activeContextKey === ROOT_HISTORY_CONTEXT ? undefined : activeContextKey
}

/** The `composition_id` a session command for the open timeline carries (`undefined` at the root). */
export function getActiveSessionCompositionId(): string | undefined {
  return activeCompositionArg(useSessionStore.getState().activeContextKey)
}

/**
 * Runs `task` after every queued bridge task. The task that drains the queue re-projects the
 * session first when a command skipped its projection, so its promise and `flush()` settle on
 * stores that show the session.
 */
function enqueueBridgeTask<T>(task: () => Promise<T>): Promise<T> {
  pendingBridgeTasks += 1
  const run = async (): Promise<T> => {
    try {
      return await task()
    } finally {
      pendingBridgeTasks -= 1
      if (pendingBridgeTasks === 0 && projectionStale) await reprojectStaleSession()
    }
  }
  const next = dispatchChain.then(run, run)
  dispatchChain = next.then(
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
    return state.sessionOpen && state.transactionDepth === 0 && pendingBridgeTasks === 0
  }
  if (!bridge || !settled()) return
  const epoch = mutationEpoch
  try {
    const json = await bridge.projectJson()
    if (mutationEpoch !== epoch || !settled()) return
    const currentMeta = useSessionStore.getState().displayMeta
    const projected = projectSessionJsonToStores(json, currentMeta)
    projectionStale = false
    useSessionStore.setState({
      lastCommittedDoc: projected,
      displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
    })
  } catch (err) {
    console.error('[useSessionStore] re-projection failed:', err)
  }
}

/** Re-projects a stale session once nothing is queued, e.g. when a transaction ends. */
function reprojectWhenSettled(): void {
  if (!projectionStale || pendingBridgeTasks > 0) return
  void enqueueBridgeTask(async () => {})
}

export const useSessionStore = create<SessionStoreState & SessionStoreActions>()((set, get) => {
  const pushHistoryEntry = (entry: SessionHistoryEntry) => {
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
    set((state) => {
      if (!state.undoEntries.includes(entry)) return state
      const restoresRedo =
        redo !== undefined &&
        state.undoEntries[state.undoEntries.length - 1] === entry &&
        state.redoEntries === redo.left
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
    })
  }

  /**
   * Opens the session on `doc`. When the engine refuses, its reason is recorded for the user, with
   * where to open from so the next edit can try again, and the error is rethrown.
   */
  const openSession = async (
    bridge: SessionBridge,
    doc: CanonicalProjectDoc,
    journalPath: string,
    media: Record<string, string> | undefined,
  ): Promise<number> => {
    try {
      const rev = await bridge.openWithJournal(JSON.stringify(doc), journalPath, media)
      refusedOpen = null
      if (get().sessionRefusal !== null) set({ sessionRefusal: null })
      return rev
    } catch (err) {
      refusedOpen = { journalPath, media }
      set({ sessionOpen: false, sessionRefusal: sessionRefusalReason(err) })
      throw err
    }
  }

  /**
   * Opens the refused project again on `doc`, the timeline of the latest edit made without a
   * session. Once it opens, the undo steps of the edits made without it go: the new session cannot
   * undo them. Another refusal only updates the reason.
   */
  const reopenRefusedSession = async (bridge: SessionBridge, doc: CanonicalProjectDoc) => {
    const target = refusedOpen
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

  const commitDocDiff = (
    command: TimelineCommand,
    beforeDoc: CanonicalProjectDoc | null,
    beforeUi?: UiMarkerInOutSnapshot,
  ): boolean => {
    const afterDoc = buildCanonicalProjectSnapshot()
    if (!afterDoc) return false
    const nextMeta = mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta())
    const baseDoc = beforeDoc ?? get().lastCommittedDoc
    if (!baseDoc) {
      mutationEpoch += 1
      pushLabelEntry(command)
      set({ lastCommittedDoc: afterDoc, displayMeta: nextMeta, revision: get().revision + 1 })
      return true
    }
    const patch = buildMinimalSessionPatch(baseDoc, afterDoc)
    if (patch && patch.ops.length === 0) {
      if (beforeUi) {
        const afterUi = captureMarkerInOutSnapshot()
        if (!sameMarkerInOut(beforeUi, afterUi)) {
          pushHistoryEntry({
            command,
            timestamp: Date.now(),
            uiOnly: { before: beforeUi, after: afterUi },
          })
          set({ displayMeta: nextMeta })
          return true
        }
      }
      set({ displayMeta: nextMeta })
      return false
    }
    const activeComp = activeCompositionArg(get().activeContextKey) ?? null
    const typedCmd = buildTypedEditorCommand(command, baseDoc, afterDoc, activeComp)
    if (!typedCmd) {
      set({ displayMeta: nextMeta })
      return false
    }
    const cmdEpoch = ++mutationEpoch
    const raced = undoRedoInFlight > 0
    if (raced) racedEditDuringUndoRedo = true
    const clearedRedo = get().redoEntries
    const entry = pushLabelEntry(command)
    const leftRedo = get().redoEntries
    set({
      lastCommittedDoc: afterDoc,
      displayMeta: nextMeta,
      revision: get().revision + 1,
    })

    const bridge = getSessionBridge()
    if (bridge) {
      const media = afterDoc.media
      const ticket = get().sessionOpen ? 0 : ++editsWithoutSession
      void enqueueBridgeTask(async () => {
        if (!get().sessionOpen) {
          // The latest edit made without a session opens it from its own timeline, so the edits
          // committed after it apply to that session as usual and none applies twice.
          if (refusedOpen && ticket === editsWithoutSession) await reopenRefusedSession(bridge, afterDoc)
          return
        }
        let delta: SessionDelta
        try {
          delta = await bridge.applyCommand(typedCmd, undefined, media)
        } catch (err) {
          // The session keeps its timeline: the stores go back to it as the queue drains (edits
          // address items by id, so the ones queued after this still apply), and the user is told.
          dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
          projectionStale = true
          notifyRefusedChange(err)
          return
        }
        if ((raced || racedEditDuringUndoRedo) && mutationEpoch === cmdEpoch) {
          const json = await bridge.projectJson()
          const currentMeta = get().displayMeta
          const projected = projectSessionJsonToStores(json, currentMeta)
          racedEditDuringUndoRedo = false
          projectionStale = false
          set({
            revision: delta.revision,
            lastCommittedDoc: projected,
            displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
          })
          return
        }
        set({ revision: delta.revision })
      })
    }
    return true
  }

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
    activeJournalPath: null,
    sessionOpen: false,
    sessionRefusal: null,
    transactionDepth: 0,
    lastCommittedDoc: null,
    displayMeta: null,

    markSessionOpened: (doc, revision) => {
      refusedOpen = null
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
      const currentMeta = get().displayMeta
      const projected = projectSessionJsonToStores(event.projectJson, currentMeta)
      set((state) => {
        const undoEntries = trimEntriesToEngineDepth(state.undoEntries, event.undoDepth)
        const redoEntries = trimEntriesToEngineDepth(state.redoEntries, event.redoDepth)
        const topUndo = undoEntries[undoEntries.length - 1]
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          sessionOpen: true,
          sessionRefusal: null,
          pendingRecovery: null,
          revision: event.revision,
          lastCommittedDoc: projected,
          displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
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
    },

    execute: <T>(command: TimelineCommand, action: () => T): T => {
      const state = get()
      if (state.transactionDepth > 0) {
        transactionRecordedCommands.push(command)
        return action()
      }
      const beforeDoc = state.lastCommittedDoc ?? buildCanonicalProjectSnapshot()
      const beforeUi = captureMarkerInOutSnapshot()
      const result = action()
      commitDocDiff(command, beforeDoc, beforeUi)
      return result
    },

    dispatchCommand: async (command, meta, media, baseRevision, seed) => {
      const bridge = getSessionBridge()
      const entryMeta = meta ?? { type: command.op.toUpperCase() }
      const cmdEpoch = ++mutationEpoch
      const clearedRedo = get().redoEntries
      const entry = pushLabelEntry(entryMeta)
      const leftRedo = get().redoEntries
      if (seed) set((state) => ({ displayMeta: seedDisplayMeta(state.displayMeta, seed) }))
      if (!bridge) {
        set((state) => ({ revision: state.revision + 1 }))
        return null
      }
      return enqueueBridgeTask(async () => {
        let delta: SessionDelta
        try {
          delta = await bridge.applyCommand(command, baseRevision, media)
        } catch (err) {
          dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
          throw err
        }
        if (mutationEpoch === cmdEpoch) {
          const json = await bridge.projectJson()
          const currentMeta = get().displayMeta
          const projected = projectSessionJsonToStores(json, currentMeta)
          projectionStale = false
          set({
            revision: delta.revision,
            lastCommittedDoc: projected,
            displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
          })
        } else {
          // A newer mutation started while the session applied this command; the task that drains
          // the queue re-projects, so the stores do not keep missing this command's result.
          projectionStale = true
          set((state) => ({ revision: Math.max(state.revision, delta.revision) }))
        }
        return delta
      })
    },

    beginTransaction: () => {
      const current = get().transactionDepth
      if (current === 0) {
        transactionStartDoc = get().lastCommittedDoc ?? buildCanonicalProjectSnapshot()
        transactionStartMeta = captureUiDisplayMeta()
        transactionStartUi = captureMarkerInOutSnapshot()
        transactionRecordedCommands = []
      }
      set({ transactionDepth: current + 1 })
    },

    commitTransaction: (command) => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth > 0) {
        return { committed: false, commands: [] }
      }
      const beforeDoc = transactionStartDoc
      const beforeUi = transactionStartUi ?? undefined
      const commands = [...transactionRecordedCommands]
      transactionStartDoc = null
      transactionStartMeta = null
      transactionStartUi = null
      transactionRecordedCommands = []
      const committed = commitDocDiff(command, beforeDoc, beforeUi)
      reprojectWhenSettled()
      return { committed, commands }
    },

    rollbackTransaction: () => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) {
        const startDoc = transactionStartDoc
        const startMeta = transactionStartMeta
        transactionStartDoc = null
        transactionStartMeta = null
        transactionStartUi = null
        transactionRecordedCommands = []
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
        transactionStartDoc = null
        transactionStartMeta = null
        transactionStartUi = null
        transactionRecordedCommands = []
        reprojectWhenSettled()
      }
    },

    undo: async () => {
      const state = get()
      if (state.undoEntries.length === 0) return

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
      const popped = state.undoEntries[state.undoEntries.length - 1]!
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
        applyMarkerInOutSnapshot(popped.uiOnly.before)
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
        return
      }

      const bridge = getSessionBridge()
      if (bridge) {
        const compId = activeCompositionArg(state.activeContextKey)
        const myEpoch = ++mutationEpoch
        undoRedoInFlight += 1
        await enqueueBridgeTask(async () => {
          try {
            const delta = await bridge.undo(compId)
            if (mutationEpoch !== myEpoch) {
              set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
              return
            }
            const json = await bridge.projectJson()
            const currentMeta = get().displayMeta
            const projected = projectSessionJsonToStores(json, currentMeta)
            projectionStale = false
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (err) {
            if (mutationEpoch === myEpoch) {
              set(prevStack)
            }
            throw err
          } finally {
            undoRedoInFlight = Math.max(0, undoRedoInFlight - 1)
          }
        })
      }
    },

    redo: async () => {
      const state = get()
      if (state.redoEntries.length === 0) return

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
      const popped = state.redoEntries[state.redoEntries.length - 1]!
      const nextRedo = state.redoEntries.slice(0, -1)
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
        applyMarkerInOutSnapshot(popped.uiOnly.after)
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
        return
      }

      const bridge = getSessionBridge()
      if (bridge) {
        const compId = activeCompositionArg(state.activeContextKey)
        const myEpoch = ++mutationEpoch
        undoRedoInFlight += 1
        await enqueueBridgeTask(async () => {
          try {
            const delta = await bridge.redo(compId)
            if (mutationEpoch !== myEpoch) {
              set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
              return
            }
            const json = await bridge.projectJson()
            const currentMeta = get().displayMeta
            const projected = projectSessionJsonToStores(json, currentMeta)
            projectionStale = false
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (err) {
            if (mutationEpoch === myEpoch) {
              set(prevStack)
            }
            throw err
          } finally {
            undoRedoInFlight = Math.max(0, undoRedoInFlight - 1)
          }
        })
      }
    },

    saveSession: async (destination, uiMetadataJson) => {
      const bridge = getSessionBridge()
      if (!bridge) return null
      return enqueueBridgeTask(async () => {
        if (!get().sessionOpen) return null
        const rev = await bridge.saveProject(destination, uiMetadataJson)
        set({ revision: rev })
        return rev
      })
    },

    setJournalPath: (journalPath) => {
      set({ activeJournalPath: journalPath })
    },

    openSessionForProject: async (projectId, doc, journalPath, media) => {
      const bridge = getSessionBridge()
      ensureRecoveryListener(bridge)
      const currentMeta = captureUiDisplayMeta()
      if (!bridge) {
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
      const status = await bridge.checkJournal(journalPath)
      const hasPending = status.exists && status.recoverable && status.entryCount > 0
      refusedOpen = null
      set({
        activeJournalPath: journalPath,
        pendingRecovery: hasPending ? { projectId, journalPath, status, media } : null,
        sessionOpen: false,
        sessionRefusal: null,
        lastCommittedDoc: doc,
        displayMeta: mergeDisplayMeta(get().displayMeta, currentMeta),
      })
      if (!hasPending) {
        await enqueueBridgeTask(async () => {
          if (get().pendingRecovery) return
          const rev = await openSession(bridge, doc, journalPath, media ?? doc.media)
          set({
            sessionOpen: true,
            revision: rev,
            lastCommittedDoc: doc,
            displayMeta: mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta()),
          })
        })
      }
      return status
    },

    checkJournalForProject: async (projectId, journalPath, media) => {
      const bridge = getSessionBridge()
      if (!bridge) {
        set({ activeJournalPath: journalPath, pendingRecovery: null })
        return null
      }
      const status = await bridge.checkJournal(journalPath)
      const hasPending = status.exists && status.recoverable && status.entryCount > 0
      set({
        activeJournalPath: journalPath,
        pendingRecovery: hasPending ? { projectId, journalPath, status, media } : null,
      })
      if (!hasPending && get().sessionOpen && get().lastCommittedDoc) {
        await enqueueBridgeTask(async () => {
          const doc = get().lastCommittedDoc
          if (!doc || !get().sessionOpen || get().pendingRecovery) return
          const rev = await bridge.openWithJournal(
            JSON.stringify(doc),
            journalPath,
            media ?? doc.media,
          )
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
      return enqueueBridgeTask(async () => {
        const mergedMedia = {
          ...(get().lastCommittedDoc?.media ?? {}),
          ...(pending.media ?? {}),
        }
        const rev = await bridge.recoverJournal(
          pending.journalPath,
          Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
        )
        const json = await bridge.projectJson()
        const currentMeta = get().displayMeta
        const projected = projectSessionJsonToStores(json, currentMeta)
        set({
          pendingRecovery: null,
          sessionOpen: true,
          revision: rev,
          lastCommittedDoc: projected,
          displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
        })
        useTimelineSettingsStore.getState().markDirty()
        return rev
      })
    },

    discardPendingJournal: async () => {
      const pending = get().pendingRecovery
      const bridge = getSessionBridge()
      set({ pendingRecovery: null })
      if (pending && bridge) {
        await enqueueBridgeTask(async () => {
          await bridge.discardJournal(pending.journalPath)
          const doc = get().lastCommittedDoc
          if (doc) {
            const rev = await openSession(bridge, doc, pending.journalPath, pending.media ?? doc.media)
            set({ sessionOpen: true, revision: rev })
          }
        })
      }
    },

    resetSession: () => {
      const bridge = getSessionBridge()
      if (bridge?.closeSession && get().sessionOpen) {
        void enqueueBridgeTask(async () => {
          await bridge.closeSession!()
        })
      }
      transactionStartDoc = null
      transactionStartMeta = null
      transactionStartUi = null
      transactionRecordedCommands = []
      projectionStale = false
      refusedOpen = null
      editsWithoutSession = 0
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
        activeJournalPath: null,
        sessionOpen: false,
        sessionRefusal: null,
        transactionDepth: 0,
        lastCommittedDoc: null,
        displayMeta: null,
      })
    },

    setActiveContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) return
      const incoming = state.historyByContext[key] ?? { undoEntries: [], redoEntries: [] }
      const { [key]: _ignored, ...others } = state.historyByContext
      const topUndo = incoming.undoEntries[incoming.undoEntries.length - 1]
      const topRedo = incoming.redoEntries[incoming.redoEntries.length - 1]
      set({
        historyByContext: {
          ...others,
          [state.activeContextKey]: { undoEntries: state.undoEntries, redoEntries: state.redoEntries },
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
      transactionStartDoc = null
      transactionStartMeta = null
      transactionStartUi = null
      transactionRecordedCommands = []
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
      })
    },

    flush: () => dispatchChain,

    getLastCommandType: () => get().lastCommandType,
    getUndoLabel: () => get().undoLabel,
    getRedoLabel: () => get().redoLabel,
    getHistoryEntries: () => {
      const state = get()
      const parked = Object.values(state.historyByContext).flatMap((ctx) => ctx.undoEntries)
      return [...state.undoEntries, ...parked]
    },
  }
})

registerSessionContextSync((compositionId) => {
  useSessionStore.getState().setActiveContext(compositionId)
})
