import { create } from 'zustand'
import type { TimelineCommand, CommandEntry, TimelineSnapshot } from './commands/types'
import { captureSnapshot, restoreSnapshot, snapshotsEqual } from './commands/snapshot'
import { useSettingsStore } from '@/features/timeline/deps/settings'
import { formatTimelineCommandLabel } from './commands/labels'
import { emitUiSound } from '@/shared/ui/ui-sound'
import { useTimelineSettingsStore } from './timeline-settings-store'

export const ROOT_HISTORY_CONTEXT = '__root__'

function historyContextKey(compositionId: string | null): string {
  return compositionId ?? ROOT_HISTORY_CONTEXT
}

interface HistoryStacks {
  undoStack: CommandEntry[]
  redoStack: CommandEntry[]
}

interface CommandStoreState {
  undoStack: CommandEntry[]
  redoStack: CommandEntry[]
  canUndo: boolean
  canRedo: boolean
  stacksByContext: Record<string, HistoryStacks>
  activeContextKey: string
}

interface CommandStoreActions {
  execute: <T>(command: TimelineCommand, action: () => T) => T

  undo: () => void

  redo: () => void

  clearHistory: () => void

  getLastCommandType: () => string | null

  getUndoLabel: () => string | null

  getRedoLabel: () => string | null

  addUndoEntry: (command: TimelineCommand, beforeSnapshot: TimelineSnapshot) => void

  setActiveContext: (compositionId: string | null) => void

  removeContext: (compositionId: string) => void
}

export const useTimelineCommandStore = create<CommandStoreState & CommandStoreActions>()(
  (set, get) => ({
    undoStack: [],
    redoStack: [],
    canUndo: false,
    canRedo: false,
    stacksByContext: {},
    activeContextKey: ROOT_HISTORY_CONTEXT,

    execute: <T>(command: TimelineCommand, action: () => T): T => {
      const beforeSnapshot = captureSnapshot()

      const result = action()

      const afterSnapshot = captureSnapshot()

      if (!snapshotsEqual(beforeSnapshot, afterSnapshot)) {
        const maxHistory = useSettingsStore.getState().maxUndoHistory
        set((state) => ({
          undoStack: [
            ...state.undoStack.slice(-(maxHistory - 1)),
            { command, beforeSnapshot, timestamp: Date.now() },
          ],
          redoStack: [],
          canUndo: true,
          canRedo: false,
        }))
      }

      return result
    },

    undo: () => {
      const { undoStack } = get()
      if (undoStack.length === 0) return

      const currentSnapshot = captureSnapshot()
      const entry = undoStack[undoStack.length - 1]!

      restoreSnapshot(entry.beforeSnapshot)
      useTimelineSettingsStore.getState().markDirty()
      emitUiSound('select')

      set((state) => ({
        undoStack: state.undoStack.slice(0, -1),
        redoStack: [
          ...state.redoStack,
          { command: entry.command, beforeSnapshot: currentSnapshot, timestamp: entry.timestamp },
        ],
        canUndo: state.undoStack.length > 1,
        canRedo: true,
      }))
    },

    redo: () => {
      const { redoStack } = get()
      if (redoStack.length === 0) return

      const currentSnapshot = captureSnapshot()
      const entry = redoStack[redoStack.length - 1]!

      restoreSnapshot(entry.beforeSnapshot)
      useTimelineSettingsStore.getState().markDirty()
      emitUiSound('select')

      set((state) => ({
        redoStack: state.redoStack.slice(0, -1),
        undoStack: [
          ...state.undoStack,
          { command: entry.command, beforeSnapshot: currentSnapshot, timestamp: entry.timestamp },
        ],
        canUndo: true,
        canRedo: state.redoStack.length > 1,
      }))
    },

    clearHistory: () =>
      set({
        undoStack: [],
        redoStack: [],
        canUndo: false,
        canRedo: false,
        stacksByContext: {},
      }),

    getLastCommandType: () => {
      const { undoStack } = get()
      if (undoStack.length === 0) return null
      const entry = undoStack[undoStack.length - 1]
      return entry ? entry.command.type : null
    },

    getUndoLabel: () => {
      const { undoStack } = get()
      if (undoStack.length === 0) return null
      const entry = undoStack[undoStack.length - 1]
      return entry ? formatTimelineCommandLabel(entry.command) : null
    },

    getRedoLabel: () => {
      const { redoStack } = get()
      if (redoStack.length === 0) return null
      const entry = redoStack[redoStack.length - 1]
      return entry ? formatTimelineCommandLabel(entry.command) : null
    },

    addUndoEntry: (command: TimelineCommand, beforeSnapshot: TimelineSnapshot) => {
      const afterSnapshot = captureSnapshot()

      if (!snapshotsEqual(beforeSnapshot, afterSnapshot)) {
        const maxHistory = useSettingsStore.getState().maxUndoHistory
        set((state) => ({
          undoStack: [
            ...state.undoStack.slice(-(maxHistory - 1)),
            { command, beforeSnapshot, timestamp: Date.now() },
          ],
          redoStack: [],
          canUndo: true,
          canRedo: false,
        }))
      }
    },

    setActiveContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) return

      const incoming = state.stacksByContext[key] ?? { undoStack: [], redoStack: [] }
      const { [key]: _incoming, ...others } = state.stacksByContext
      set({
        stacksByContext: {
          ...others,
          [state.activeContextKey]: { undoStack: state.undoStack, redoStack: state.redoStack },
        },
        activeContextKey: key,
        undoStack: incoming.undoStack,
        redoStack: incoming.redoStack,
        canUndo: incoming.undoStack.length > 0,
        canRedo: incoming.redoStack.length > 0,
      })
    },

    removeContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) {
        set({ undoStack: [], redoStack: [], canUndo: false, canRedo: false })
        return
      }
      if (!(key in state.stacksByContext)) return
      const { [key]: _removed, ...others } = state.stacksByContext
      set({ stacksByContext: others })
    },
  }),
)
