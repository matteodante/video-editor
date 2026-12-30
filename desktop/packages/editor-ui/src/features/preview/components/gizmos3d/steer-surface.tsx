import { useCallback, useEffect, useEffectEvent, useRef, useState } from 'react'
import { useSessionStore } from '@/features/preview/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePendingDraft } from '@/shared/ui/property-controls/pending-drafts'
import {
  dollyFactor,
  dollyView,
  isFlatView,
  orbitView,
  panView,
  type CameraViewPreset,
  type CustomCameraOrbit,
  type ViewTool,
} from './math3d'
import { steerEdit, steerMove } from './scene-commands'
import {
  createWheelRun,
  editGesture,
  isGestureRunning,
  useSceneGesture,
  type Gesture,
} from './scene-edit'
import { DEFAULT_CUSTOM_ORBIT, useScene3DViewportStore, viewIdOf } from './scene3d-viewport-store'

const TOOL_CURSOR: Record<ViewTool, string> = {
  look: 'cursor-grab active:cursor-grabbing',
  orbit: 'cursor-move',
  pan: 'cursor-grab active:cursor-grabbing',
  dolly: 'cursor-ns-resize',
  roll: 'cursor-ew-resize',
}

/** The bar stays a bar while a tool is on. */
const STAYS_CLICKABLE = '[data-scene3d-bar]'
/** Escape belongs to these first. */
const HAS_OWN_ESCAPE =
  'input, textarea, [contenteditable="true"], [role="dialog"], [role="menu"], [role="listbox"]'

const isInside = (event: Event, selector: string) =>
  event.target instanceof Element && event.target.closest(selector) !== null

/** What a press in an inspection view does whatever the tool is. */
export function heldTool(
  { button, altKey }: Pick<PointerEvent, 'button' | 'altKey'>,
  preset: CameraViewPreset,
): ViewTool | null {
  if (preset === 'activeCamera') return null
  if (button === 1) return 'pan'
  if (button === 0 && altKey) return isFlatView(preset) ? 'pan' : 'orbit'
  return null
}

const LINE_PX = 16
const PAGE_PX = 400

/** A turn of the wheel as the drag that does the same. A pinch comes as a small turn with Ctrl. */
export function wheelDragPx({
  deltaY,
  deltaMode,
  ctrlKey,
}: Pick<WheelEvent, 'deltaY' | 'deltaMode' | 'ctrlKey'>): number {
  const px = deltaY * (deltaMode === 1 ? LINE_PX : deltaMode === 2 ? PAGE_PX : 1)
  return px * (ctrlKey ? 2.5 : 0.375)
}

/** The orbit a drag of `dx`, `dy` player pixels leaves an inspection view with. */
export function moveView(
  tool: ViewTool,
  preset: CameraViewPreset,
  from: CustomCameraOrbit,
  dx: number,
  dy: number,
  scale: number,
  canvasWidth: number,
): CustomCameraOrbit {
  switch (tool) {
    case 'orbit':
      return orbitView(from, dx, dy)
    case 'pan':
      return panView(preset, from, dx / scale, dy / scale, canvasWidth)
    case 'dolly':
      return dollyView(preset, from, dollyFactor(dy), canvasWidth)
    case 'look':
    case 'roll':
      return from
  }
}

interface SteerSurfaceProps {
  /** Null when there is none, or when it has nothing to move here. */
  tool: ViewTool | null
  viewPreset: CameraViewPreset
  compositionId: string | null
  canvasWidth: number
  /** Player pixels for one canvas pixel. */
  scale: number
  /** The camera one looks through, when it may be moved. */
  cameraId: string | null
  /** The 3D layer the camera turns around, comes closer to and slides along. */
  pivotItemId: string | null
}

/**
 * Turns, slides and brings closer what one looks at. In an inspection view that is the view,
 * which nobody stores. In the camera's view it is the camera.
 */
export function SteerSurface({
  tool,
  viewPreset,
  compositionId,
  canvasWidth,
  scale,
  cameraId,
  pivotItemId,
}: SteerSurfaceProps) {
  const surfaceRef = useRef<HTMLDivElement | null>(null)
  const startGesture = useSceneGesture()
  const isCameraView = viewPreset === 'activeCamera'
  const viewId = viewIdOf(compositionId, viewPreset)

  const viewGesture = (used: ViewTool): Gesture => {
    const { orbits, setOrbit } = useScene3DViewportStore.getState()
    const from = orbits[viewId] ?? DEFAULT_CUSTOM_ORBIT
    return {
      move: (dx, dy) =>
        setOrbit(viewId, moveView(used, viewPreset, from, dx, dy, scale, canvasWidth)),
      finish: () => {},
      cancel: () => setOrbit(viewId, from),
    }
  }
  const cameraGesture = (used: ViewTool, id: string): Gesture => {
    const camera = { cameraId: id, frame: usePlaybackStore.getState().currentFrame, compositionId }
    const { layoutsByItemId } = useScene3DViewportStore.getState()
    const pivot = (pivotItemId && layoutsByItemId[pivotItemId]?.center) || null
    return editGesture(
      (dx, dy) => steerEdit(camera, steerMove(used, dx, dy, scale, pivot)),
      compositionId,
    )
  }

  const [wheel] = useState(createWheelRun)
  /** An undo or another composition does not wait for the wheel to rest. A closed project has gone. */
  const finishWheel = useCallback(() => {
    if (useSessionStore.getState().sessionOpen) wheel.finish()
    else wheel.cancel()
  }, [wheel])
  const wheelDraft = usePendingDraft(finishWheel)

  const onPointerDown = useEffectEvent((event: PointerEvent) => {
    wheel.finish()
    if (isInside(event, STAYS_CLICKABLE)) return
    const used = heldTool(event, viewPreset) ?? (event.button === 0 ? tool : null)
    if (!used || (isCameraView && !cameraId)) return
    // Without the mouse press that follows, no layer moves and no selection box opens.
    event.preventDefault()
    event.stopPropagation()
    startGesture(event, isCameraView ? cameraGesture(used, cameraId!) : viewGesture(used))
  })

  const onWheel = useEffectEvent((event: WheelEvent) => {
    if (isInside(event, STAYS_CLICKABLE) || (isCameraView && (!tool || !cameraId))) return
    event.preventDefault()
    event.stopPropagation()
    if (isGestureRunning()) return
    const px = wheelDragPx(event)
    if (isCameraView) {
      wheel.turn(px, () => cameraGesture('dolly', cameraId!))
      wheelDraft.hold()
      return
    }
    const surface = surfaceRef.current
    if (!surface) return
    const box = surface.getBoundingClientRect()
    const { orbits, setOrbit } = useScene3DViewportStore.getState()
    const pointer = [
      (event.clientX - box.left - box.width / 2) / scale,
      (event.clientY - box.top - box.height / 2) / scale,
    ] as const
    setOrbit(
      viewId,
      dollyView(
        viewPreset,
        orbits[viewId] ?? DEFAULT_CUSTOM_ORBIT,
        dollyFactor(px),
        canvasWidth,
        pointer,
      ),
    )
  })

  const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (event.key !== 'Escape' || isGestureRunning()) return
    // Focus can still be on a compact tool while its popover finishes closing.
    if (isInside(event, HAS_OWN_ESCAPE) && !isInside(event, '[data-scene3d-bar][data-state="closed"]')) return
    if (!wheel.cancel()) {
      if (!tool) return
      useScene3DViewportStore.getState().clearViewTool()
    }
    event.preventDefault()
    event.stopPropagation()
  })

  // Above the layers and the handles, and React listens to the wheel without a way to stop it.
  useEffect(() => {
    const picture = surfaceRef.current?.parentElement
    if (!picture) return
    const pointer = (event: PointerEvent) => onPointerDown(event)
    const turn = (event: WheelEvent) => onWheel(event)
    const key = (event: KeyboardEvent) => onKeyDown(event)
    picture.addEventListener('pointerdown', pointer, true)
    picture.addEventListener('wheel', turn, { capture: true, passive: false })
    window.addEventListener('keydown', key, true)
    return () => {
      picture.removeEventListener('pointerdown', pointer, true)
      picture.removeEventListener('wheel', turn, true)
      window.removeEventListener('keydown', key, true)
    }
  }, [])

  // Another camera, view, frame or tool is another gesture, and so is another project.
  const frame = usePlaybackStore((s) => s.currentFrame)
  const sessionOpen = useSessionStore((s) => s.sessionOpen)
  useEffect(() => finishWheel, [cameraId, finishWheel, frame, sessionOpen, tool, viewId])

  return (
    <div
      ref={surfaceRef}
      data-testid="scene3d-steer-surface"
      data-gizmo="3d"
      data-tool={tool ?? undefined}
      aria-hidden="true"
      className={`absolute inset-0 z-[44] ${
        tool ? `pointer-events-auto touch-none ${TOOL_CURSOR[tool]}` : 'pointer-events-none'
      }`}
    />
  )
}
