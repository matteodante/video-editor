/**
 * `studio.history`: the undo history of the active editing context (design
 * §4.2, §4.4).
 *
 * The history lives in Rust `Session` (mirrored as read-only depth/labels in
 * `session-store.ts`), one undo/redo stack pair per editing context. `undo` and
 * `redo` drive `useSessionStore` -> `HostBridge.session`. They are never wrapped
 * in `transaction`.
 *
 * Labels are the ones the undo button shows: `session-store.ts` formats the top
 * entry with `formatTimelineCommandLabel` (`commands/labels.ts`), so an SDK entry
 * labelled `CLIPS_SPLIT` reads as `Clips Split`, exactly like the UI tooltip.
 */

import { useSessionStore } from '@/features/timeline/stores/session-store'
import { invalidArgumentError } from '../errors'
import type { HistoryApi } from '../types'

/**
 * The number of steps a call asked for, which must be a positive integer.
 * @throws INVALID_ARGUMENT when it is not a positive integer
 */
function requireSteps(value: unknown, method: string): number {
  if (typeof value === 'number' && Number.isInteger(value) && value > 0) return value
  throw invalidArgumentError({
    method,
    argument: 'steps',
    expectation: 'a positive integer',
    value,
  })
}

/**
 * Take up to `count` entries off one of the store's stacks and return how many
 * were taken. `remaining` is the stack's length and `move` takes one entry off
 * it, so a stack shorter than `count` stops the loop with what it had.
 */
function stepHistory(count: number, remaining: () => number, move: () => void): number {
  let moved = 0
  while (moved < count && remaining() > 0) {
    move()
    moved += 1
  }
  return moved
}

/**
 * The history namespace, over Rust `Session` via `useSessionStore`.
 * @example createHistoryApi().depth()
 */
export function createHistoryApi(): HistoryApi {
  return {
    undo(steps = 1) {
      const requested = requireSteps(steps, 'history.undo')
      if (useSessionStore.getState().transactionDepth > 0) return 0
      return stepHistory(
        requested,
        () => useSessionStore.getState().undoDepth,
        () => {
          void useSessionStore.getState().undo().catch(() => {})
        },
      )
    },

    redo(steps = 1) {
      const requested = requireSteps(steps, 'history.redo')
      if (useSessionStore.getState().transactionDepth > 0) return 0
      return stepHistory(
        requested,
        () => useSessionStore.getState().redoDepth,
        () => {
          void useSessionStore.getState().redo().catch(() => {})
        },
      )
    },

    canUndo() {
      return useSessionStore.getState().canUndo
    },

    canRedo() {
      return useSessionStore.getState().canRedo
    },

    undoLabel() {
      return useSessionStore.getState().getUndoLabel()
    },

    redoLabel() {
      return useSessionStore.getState().getRedoLabel()
    },

    clear() {
      useSessionStore.getState().clearHistory()
    },

    depth() {
      return useSessionStore.getState().undoDepth
    },
  }
}
