import { monitorTarget, previewWithLayers } from '@/shared/state/preview-bridge/preview-layers'
import { useCallback, useEffect, useRef } from 'react'
import type { EditorCommand } from '@editor/host-bridge'
import { getHostBridge } from '@/studio/desktop/bridge'
import { getActiveSessionCompositionId, packTypedCommand, useSessionStore } from '@/features/preview/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import {
  suppressPendingReleaseClick,
  suppressReleaseClick,
} from '../../utils/gizmo-transform-interaction'
import { useScene3DViewportStore } from './scene3d-viewport-store'

/** A change of the scene: the picture shows its commands while the person holds it. */
export interface SceneEdit {
  readonly commands: readonly EditorCommand[]
  /** Stores the same commands as one undo step. */
  readonly store: () => void
}

/** `type` names the undo step. */
export function commandEdit(type: string, command: EditorCommand): SceneEdit {
  return {
    commands: [command],
    store: () => useSessionStore.getState().submitTypedCommand(command, { type }),
  }
}

/** Shows an edit without storing it. Each one replaces the one before, so pass the whole gesture. */
export function showEdit({ commands }: SceneEdit, compositionId: string | null): void {
  const document = getHostBridge()?.document
  if (!document?.previewCommand) return
  // Back where it started: what the last edit showed goes too.
  if (commands.length === 0) return dropEdit()
  const command = packTypedCommand(commands, compositionId ?? undefined, false)
  previewWithLayers(document, command, monitorTarget(compositionId))
  const { revision } = useSessionStore.getState()
  useScene3DViewportStore.getState().setLiveEdit({ command, compositionId, revision })
}

/** Takes back what `showEdit` shows. Another composition on screen has replaced it already. */
export function dropEdit(): void {
  const { liveEdit, setLiveEdit } = useScene3DViewportStore.getState()
  if (!liveEdit) return
  setLiveEdit(null)
  const { compositionId } = liveEdit
  if (compositionId !== (getActiveSessionCompositionId() ?? null)) return
  previewWithLayers(getHostBridge()?.document, null, monitorTarget(compositionId))
}

/** Stores an edit. The picture keeps showing it until the engine has it, or refuses it. */
export function storeEdit(edit: SceneEdit): void {
  const { liveEdit } = useScene3DViewportStore.getState()
  const before = useSessionStore.getState().undoEntries.at(-1)
  edit.store()
  const step = useSessionStore.getState().undoEntries.at(-1)
  if (!liveEdit) return
  const settled = () => {
    if (useScene3DViewportStore.getState().liveEdit !== liveEdit) return
    const { undoEntries, redoEntries, revision } = useSessionStore.getState()
    // A refused step has left the history. Another change can move the session on meanwhile.
    const isStored =
      step !== undefined &&
      step !== before &&
      revision !== liveEdit.revision &&
      (undoEntries.includes(step) || redoEntries.includes(step))
    // The commit has ended the preview already.
    if (isStored) useScene3DViewportStore.getState().setLiveEdit(null)
    else dropEdit()
  }
  void useSessionStore.getState().flush().then(settled, settled)
}

/** What a drag does. Distances are in player pixels from the press. */
export interface Gesture {
  /** It changes the scene as it was at the press, so it ends when something else is edited. */
  readonly isEdit?: boolean
  move: (dx: number, dy: number) => void
  /** `moved` is false when the drag was only a click. */
  finish: (moved: boolean) => void
  cancel: () => void
}

/** A drag that shows an edit and stores it at the end. */
export function editGesture(
  edit: (dx: number, dy: number) => SceneEdit,
  compositionId: string | null,
): Gesture {
  let last: SceneEdit | null = null
  return {
    isEdit: true,
    move: (dx, dy) => {
      last = edit(dx, dy)
      showEdit(last, compositionId)
    },
    finish: () => {
      if (last) storeEdit(last)
    },
    cancel: dropEdit,
  }
}

/** A hand that clicks trembles by less than this. */
const CLICK_SLOP_PX = 3

export type Press = Pick<PointerEvent, 'pointerId' | 'clientX' | 'clientY' | 'target'>

let cancelRunning: (() => void) | null = null
let cancelRunningEdit: (() => void) | null = null

export function isGestureRunning(): boolean {
  return cancelRunning !== null
}

/**
 * Follows a press until the pointer comes up. The returned function gives the gesture up. There is
 * one gesture at a time: a new one gives up the last.
 */
export function startGesture(press: Press, gesture: Gesture): () => void {
  cancelRunning?.()
  let moved = false
  let over = false
  const isOther = (event: PointerEvent) => event.pointerId !== press.pointerId

  const end = () => {
    over = true
    cancelRunning = null
    cancelRunningEdit = null
    window.removeEventListener('blur', cancel)
    window.removeEventListener('pointermove', onMove)
    window.removeEventListener('pointerup', onUp)
    window.removeEventListener('pointercancel', onPointerCancel)
    window.removeEventListener('keydown', onKeyDown, true)
  }
  const cancel = () => {
    if (over) return
    end()
    gesture.cancel()
    suppressPendingReleaseClick()
  }
  const onMove = (event: PointerEvent) => {
    if (isOther(event)) return
    // The button came up where the window could not see it.
    if (event.pointerType === 'mouse' && event.buttons === 0) return cancel()
    const dx = event.clientX - press.clientX
    const dy = event.clientY - press.clientY
    if (!moved && Math.hypot(dx, dy) < CLICK_SLOP_PX) return
    moved = true
    gesture.move(dx, dy)
  }
  const onUp = (event: PointerEvent) => {
    if (isOther(event)) return
    end()
    suppressReleaseClick()
    gesture.finish(moved)
  }
  const onPointerCancel = (event: PointerEvent) => {
    if (!isOther(event)) cancel()
  }
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape') return
    event.preventDefault()
    event.stopImmediatePropagation()
    cancel()
  }

  window.addEventListener('blur', cancel)
  window.addEventListener('pointermove', onMove)
  window.addEventListener('pointerup', onUp)
  window.addEventListener('pointercancel', onPointerCancel)
  window.addEventListener('keydown', onKeyDown, true)
  // The cursor of what was pressed stays while the pointer is elsewhere.
  const pressed = press.target as Partial<Element> | null
  cancelRunning = cancel
  cancelRunningEdit = gesture.isEdit ? cancel : null
  pressed?.setPointerCapture?.(press.pointerId)
  return cancel
}

/**
 * Turns of the wheel make one gesture, a drag straight down or up, which ends when the wheel
 * rests.
 */
export function createWheelRun(restMs = 300) {
  let gesture: Gesture | null = null
  let timer: ReturnType<typeof setTimeout> | undefined
  let dy = 0
  const end = (): Gesture | null => {
    clearTimeout(timer)
    const ended = gesture
    gesture = null
    return ended
  }
  const finish = () => end()?.finish(true)
  return {
    /** `begin` makes the gesture at the first turn. */
    turn: (px: number, begin: () => Gesture) => {
      if (!gesture) {
        gesture = begin()
        dy = 0
      }
      dy += px
      gesture.move(0, dy)
      clearTimeout(timer)
      timer = setTimeout(finish, restMs)
    },
    finish,
    /** False when the wheel was at rest. */
    cancel: (): boolean => {
      const ended = end()
      ended?.cancel()
      return ended !== null
    },
  }
}

/** Starts gestures, and gives up the last one when the component goes away. */
export function useSceneGesture(): (press: Press, gesture: Gesture) => void {
  const cancelRef = useRef<(() => void) | null>(null)
  useEffect(() => () => cancelRef.current?.(), [])
  return useCallback((press, gesture) => {
    cancelRef.current = startGesture(press, gesture)
  }, [])
}

// A drag of the scene knows the frame, the selection and the composition of its press.
usePlaybackStore.subscribe((state, before) => {
  if (state.currentFrame !== before.currentFrame) cancelRunningEdit?.()
})
useSelectionStore.subscribe((state, before) => {
  if (
    state.selectedItemIds !== before.selectedItemIds ||
    state.selectedSceneObject !== before.selectedSceneObject
  ) {
    cancelRunningEdit?.()
  }
})
useSessionStore.subscribe((state, before) => {
  if (
    state.activeContextKey !== before.activeContextKey ||
    state.sessionOpen !== before.sessionOpen
  ) {
    cancelRunningEdit?.()
  }
})
useScene3DViewportStore.subscribe((state, before) => {
  if (state.viewPreset !== before.viewPreset) cancelRunningEdit?.()
})
