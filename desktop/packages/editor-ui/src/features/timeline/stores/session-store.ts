import { create } from 'zustand'
import type { EditorCommand, JournalStatus, SessionBridge, SessionDelta } from '@editor/host-bridge'
import { registerSessionContextSync } from './composition-navigation-store'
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

export const ROOT_HISTORY_CONTEXT = '__root__'

function historyContextKey(compositionId: string | null): string {
  return compositionId ?? ROOT_HISTORY_CONTEXT
}

export interface SessionHistoryEntry {
  command: TimelineCommand
  timestamp: number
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
  transactionDepth: number
  lastCommittedDoc: CanonicalProjectDoc | null
  displayMeta: UiDisplayMeta | null
}

interface SessionStoreActions {
  markSessionOpened: (doc: CanonicalProjectDoc, revision: number) => void
  onSessionDelta: (delta: SessionDelta) => void
  execute: <T>(command: TimelineCommand, action: () => T) => T
  dispatchCommand: (
    command: EditorCommand,
    meta?: TimelineCommand,
    media?: Record<string, string>,
  ) => Promise<SessionDelta | null>
  beginTransaction: () => void
  commitTransaction: (command: TimelineCommand) => { committed: boolean; commands: TimelineCommand[] }
  rollbackTransaction: () => void
  cancelTransaction: () => void
  undo: () => Promise<void>
  redo: () => Promise<void>
  saveSession: (destination: string) => Promise<number | null>
  setJournalPath: (journalPath: string | null) => void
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

let dispatchChain: Promise<void> = Promise.resolve()
let transactionStartDoc: CanonicalProjectDoc | null = null
let transactionStartMeta: UiDisplayMeta | null = null
let transactionRecordedCommands: TimelineCommand[] = []

function getSessionBridge(): SessionBridge | undefined {
  return typeof window !== 'undefined' ? window.editorHost?.session : undefined
}

function activeCompositionArg(activeContextKey: string): string | undefined {
  return activeContextKey === ROOT_HISTORY_CONTEXT ? undefined : activeContextKey
}

function enqueueBridgeTask<T>(task: () => Promise<T>): Promise<T> {
  const next = dispatchChain.then(task, task)
  dispatchChain = next.then(
    () => undefined,
    (err) => {
      console.error('[useSessionStore] bridge task failed:', err)
    },
  )
  return next
}

export const useSessionStore = create<SessionStoreState & SessionStoreActions>()((set, get) => {
  const pushLabelEntry = (command: TimelineCommand) => {
    const entry: SessionHistoryEntry = { command, timestamp: Date.now() }
    set((state) => {
      const undoEntries = [...state.undoEntries, entry]
      return {
        undoEntries,
        redoEntries: [],
        undoDepth: undoEntries.length,
        redoDepth: 0,
        canUndo: undoEntries.length > 0,
        canRedo: false,
        lastCommandType: command.type,
        undoLabel: formatTimelineCommandLabel(command),
        redoLabel: null,
      }
    })
  }

  const commitDocDiff = (command: TimelineCommand, beforeDoc: CanonicalProjectDoc | null): boolean => {
    const afterDoc = buildCanonicalProjectSnapshot()
    if (!afterDoc) return false
    const nextMeta = captureUiDisplayMeta()
    const baseDoc = beforeDoc ?? get().lastCommittedDoc
    if (!baseDoc) {
      pushLabelEntry(command)
      set({ lastCommittedDoc: afterDoc, displayMeta: nextMeta, revision: get().revision + 1 })
      return true
    }
    const patch = buildMinimalSessionPatch(baseDoc, afterDoc)
    if (patch && patch.ops.length === 0) {
      set({ displayMeta: nextMeta })
      return false
    }
    const activeComp = activeCompositionArg(get().activeContextKey) ?? null
    const typedCmd = buildTypedEditorCommand(command, baseDoc, afterDoc, activeComp)
    if (!typedCmd) {
      set({ displayMeta: nextMeta })
      return false
    }
    pushLabelEntry(command)
    set({
      lastCommittedDoc: afterDoc,
      displayMeta: nextMeta,
      revision: get().revision + 1,
    })

    const bridge = getSessionBridge()
    if (bridge) {
      const media = afterDoc.media
      void enqueueBridgeTask(async () => {
        if (!get().sessionOpen) return
        const delta = await bridge.applyCommand(typedCmd, undefined, media)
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
    transactionDepth: 0,
    lastCommittedDoc: null,
    displayMeta: null,

    markSessionOpened: (doc, revision) => {
      set({
        sessionOpen: true,
        revision,
        lastCommittedDoc: doc,
        displayMeta: captureUiDisplayMeta(),
      })
    },

    onSessionDelta: (delta) => {
      set((state) => ({
        revision: Math.max(state.revision, delta.revision),
      }))
    },

    execute: <T>(command: TimelineCommand, action: () => T): T => {
      const state = get()
      if (state.transactionDepth > 0) {
        transactionRecordedCommands.push(command)
        return action()
      }
      const beforeDoc = state.lastCommittedDoc ?? buildCanonicalProjectSnapshot()
      const result = action()
      commitDocDiff(command, beforeDoc)
      return result
    },

    dispatchCommand: async (command, meta, media) => {
      const bridge = getSessionBridge()
      const entryMeta = meta ?? { type: command.op.toUpperCase() }
      pushLabelEntry(entryMeta)
      if (!bridge) {
        set((state) => ({ revision: state.revision + 1 }))
        return null
      }
      return enqueueBridgeTask(async () => {
        const delta = await bridge.applyCommand(command, undefined, media)
        const json = await bridge.projectJson()
        const projected = projectSessionJsonToStores(json, get().displayMeta)
        set({
          revision: delta.revision,
          lastCommittedDoc: projected,
          displayMeta: captureUiDisplayMeta(),
        })
        return delta
      })
    },

    beginTransaction: () => {
      const current = get().transactionDepth
      if (current === 0) {
        transactionStartDoc = get().lastCommittedDoc ?? buildCanonicalProjectSnapshot()
        transactionStartMeta = captureUiDisplayMeta()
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
      const commands = [...transactionRecordedCommands]
      transactionStartDoc = null
      transactionStartMeta = null
      transactionRecordedCommands = []
      const committed = commitDocDiff(command, beforeDoc)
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
        transactionRecordedCommands = []
        if (startDoc) {
          projectSessionJsonToStores(JSON.stringify(startDoc), startMeta ?? get().displayMeta)
        }
      }
    },

    cancelTransaction: () => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) {
        transactionStartDoc = null
        transactionStartMeta = null
        transactionRecordedCommands = []
      }
    },

    undo: async () => {
      const state = get()
      if (state.undoEntries.length === 0) return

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

      const bridge = getSessionBridge()
      if (bridge) {
        const compId = activeCompositionArg(state.activeContextKey)
        await enqueueBridgeTask(async () => {
          const delta = await bridge.undo(compId)
          const json = await bridge.projectJson()
          const projected = projectSessionJsonToStores(json, get().displayMeta)
          set({
            revision: delta.revision,
            lastCommittedDoc: projected,
            displayMeta: captureUiDisplayMeta(),
          })
        })
      }
    },

    redo: async () => {
      const state = get()
      if (state.redoEntries.length === 0) return

      const popped = state.redoEntries[state.redoEntries.length - 1]!
      const nextRedo = state.redoEntries.slice(0, -1)
      const nextUndo = [...state.undoEntries, popped]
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

      const bridge = getSessionBridge()
      if (bridge) {
        const compId = activeCompositionArg(state.activeContextKey)
        await enqueueBridgeTask(async () => {
          const delta = await bridge.redo(compId)
          const json = await bridge.projectJson()
          const projected = projectSessionJsonToStores(json, get().displayMeta)
          set({
            revision: delta.revision,
            lastCommittedDoc: projected,
            displayMeta: captureUiDisplayMeta(),
          })
        })
      }
    },

    saveSession: async (destination) => {
      const bridge = getSessionBridge()
      if (!bridge) return null
      return enqueueBridgeTask(async () => {
        if (!get().sessionOpen) return null
        const rev = await bridge.saveProject(destination)
        set({ revision: rev })
        return rev
      })
    },

    setJournalPath: (journalPath) => {
      set({ activeJournalPath: journalPath })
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
        const projected = projectSessionJsonToStores(json, get().displayMeta)
        set({
          pendingRecovery: null,
          sessionOpen: true,
          revision: rev,
          lastCommittedDoc: projected,
          displayMeta: captureUiDisplayMeta(),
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
          if (doc && get().sessionOpen) {
            const rev = await bridge.openWithJournal(
              JSON.stringify(doc),
              pending.journalPath,
              pending.media ?? doc.media,
            )
            set({ revision: rev })
          }
        })
      }
    },

    resetSession: () => {
      transactionStartDoc = null
      transactionStartMeta = null
      transactionRecordedCommands = []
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
      transactionRecordedCommands = []
      set({
        revision: 0,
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
        sessionOpen: false,
        lastCommittedDoc: null,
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
