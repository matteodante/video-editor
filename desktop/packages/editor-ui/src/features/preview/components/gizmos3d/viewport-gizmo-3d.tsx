import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { useTranslation } from 'react-i18next'
import {
  suppressPendingReleaseClick,
  suppressReleaseClick,
} from '../../utils/gizmo-transform-interaction'
import {
  applyCameraDollyDrag,
  applyCameraOrbitDrag,
  applyCameraPanDrag,
  axisUnitVector,
  computeGizmoAxisDelta,
  projectPointToViewport,
  projectRotationRingPoints,
  vec3Add,
  vec3Scale,
  type CameraNavMode,
  type CameraViewPreset,
  type CustomCameraOrbit,
  type GizmoAxis3D,
  type GizmoMode3D,
  type Mat4,
  type Transform3DState,
  type Vec3,
} from './math3d'

const AXIS_COLORS: Record<GizmoAxis3D, string> = {
  x: '#ef4444',
  y: '#22c55e',
  z: '#3b82f6',
}

export interface ViewportGizmo3DProps {
  viewportSize: readonly [number, number]
  canvasSize: readonly [number, number]
  viewPreset: CameraViewPreset
  gizmoMode: GizmoMode3D
  cameraNavMode?: CameraNavMode
  /** From the engine: takes the space of `transform.position` to clip space. */
  viewProj: Mat4
  transform: Transform3DState
  customOrbit?: CustomCameraOrbit
  /** `initial` is the transform the drag started from. */
  onTransformChange: (next: Transform3DState, initial: Transform3DState) => void
  onTransformPreview?: (next: Transform3DState) => void
  onOrbitChange?: (next: CustomCameraOrbit) => void
  onDragActiveChange?: (active: boolean) => void
  onDragCancel?: () => void
}

interface DragState {
  kind: 'axis' | 'camera'
  axis?: GizmoAxis3D
  startX: number
  startY: number
  initialTransform: Transform3DState
  initialOrigin: Vec3
  latestTransform: Transform3DState
  moved: boolean
  initialOrbit?: CustomCameraOrbit
}

export function ViewportGizmo3D({
  viewportSize,
  canvasSize,
  viewPreset,
  gizmoMode,
  cameraNavMode = 'orbit',
  viewProj,
  transform,
  customOrbit,
  onTransformChange,
  onTransformPreview,
  onOrbitChange,
  onDragActiveChange,
  onDragCancel,
}: ViewportGizmo3DProps) {
  const { t } = useTranslation()
  const [hoveredAxis, setHoveredAxis] = useState<GizmoAxis3D | null>(null)
  const dragRef = useRef<DragState | null>(null)
  const onDragActiveChangeRef = useRef(onDragActiveChange)
  const onDragCancelRef = useRef(onDragCancel)
  const onTransformPreviewRef = useRef(onTransformPreview)
  const onTransformChangeRef = useRef(onTransformChange)
  const onOrbitChangeRef = useRef(onOrbitChange)
  onDragActiveChangeRef.current = onDragActiveChange
  onDragCancelRef.current = onDragCancel
  onTransformPreviewRef.current = onTransformPreview
  onTransformChangeRef.current = onTransformChange
  onOrbitChangeRef.current = onOrbitChange

  const [vw, vh] = viewportSize
  const origin = transform.position
  const origin2d = projectPointToViewport(viewProj, origin, viewportSize)
  const handleLength = Math.max(Math.min(canvasSize[0], canvasSize[1]) * 0.16, 80)

  const startAxisDrag = useCallback(
    (axis: GizmoAxis3D, e: ReactPointerEvent<SVGElement>) => {
      e.stopPropagation()
      e.preventDefault()
      e.currentTarget.setPointerCapture?.(e.pointerId)
      dragRef.current = {
        kind: 'axis',
        axis,
        startX: e.clientX,
        startY: e.clientY,
        initialTransform: transform,
        initialOrigin: origin,
        latestTransform: transform,
        moved: false,
      }
      onDragActiveChange?.(true)
    },
    [onDragActiveChange, origin, transform],
  )

  const startCameraDrag = useCallback(
    (e: ReactPointerEvent<SVGSVGElement>) => {
      if (!customOrbit || !onOrbitChange) return
      if (!e.altKey && e.button !== 1) return
      e.stopPropagation()
      e.preventDefault()
      e.currentTarget.setPointerCapture?.(e.pointerId)
      dragRef.current = {
        kind: 'camera',
        startX: e.clientX,
        startY: e.clientY,
        initialTransform: transform,
        initialOrigin: origin,
        latestTransform: transform,
        moved: false,
        initialOrbit: customOrbit,
      }
      onDragActiveChange?.(true)
    },
    [customOrbit, onDragActiveChange, onOrbitChange, origin, transform],
  )

  const handlePointerMove = useCallback(
    (e: ReactPointerEvent<SVGSVGElement>) => {
      const drag = dragRef.current
      if (!drag) return
      const dx = e.clientX - drag.startX
      const dy = e.clientY - drag.startY

      if (drag.kind === 'camera' && drag.initialOrbit && onOrbitChange) {
        const nextOrbit =
          cameraNavMode === 'pan'
            ? applyCameraPanDrag(drag.initialOrbit, dx, dy)
            : cameraNavMode === 'dolly'
              ? applyCameraDollyDrag(drag.initialOrbit, dy)
              : applyCameraOrbitDrag(drag.initialOrbit, dx, dy)
        onOrbitChange(nextOrbit)
        return
      }

      if (drag.kind === 'axis' && drag.axis) {
        const axis = drag.axis
        const idx = axis === 'x' ? 0 : axis === 'y' ? 1 : 2
        const init = drag.initialTransform
        let next: Transform3DState
        if (gizmoMode === 'translate') {
          const delta = computeGizmoAxisDelta(
            viewProj,
            drag.initialOrigin,
            axis,
            [dx, dy],
            viewportSize,
            handleLength,
          )
          const pos: [number, number, number] = [init.position[0], init.position[1], init.position[2]]
          pos[idx] = drag.initialOrigin[idx] + delta
          next = { ...init, position: pos }
        } else if (gizmoMode === 'rotate') {
          const degDelta = (dx - dy) * 0.5
          const rot: [number, number, number] = [init.rotation[0], init.rotation[1], init.rotation[2]]
          rot[idx] += degDelta
          next = { ...init, rotation: rot }
        } else {
          const delta = computeGizmoAxisDelta(
            viewProj,
            drag.initialOrigin,
            axis,
            [dx, dy],
            viewportSize,
            handleLength,
          )
          const scale: [number, number, number] = [init.scale[0], init.scale[1], init.scale[2]]
          scale[idx] = Math.max(1, scale[idx] + delta * 0.5)
          next = { ...init, scale }
        }
        drag.latestTransform = next
        drag.moved = true
        if (onTransformPreview) {
          onTransformPreview(next)
        } else {
          onTransformChange(next, init)
        }
      }
    },
    [
      cameraNavMode,
      gizmoMode,
      handleLength,
      onOrbitChange,
      onTransformChange,
      onTransformPreview,
      viewProj,
      viewportSize,
    ],
  )

  const handlePointerUp = useCallback(() => {
    const drag = dragRef.current
    if (!drag) return
    dragRef.current = null
    onDragActiveChange?.(false)
    if (drag.kind === 'axis') {
      if (drag.moved && onTransformPreview) {
        onTransformChange(drag.latestTransform, drag.initialTransform)
      } else if (!drag.moved) {
        onDragCancelRef.current?.()
      }
    }
    suppressReleaseClick()
  }, [onDragActiveChange, onTransformChange, onTransformPreview])

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      const drag = dragRef.current
      if (!drag) return
      event.preventDefault()
      event.stopPropagation()
      dragRef.current = null
      onDragActiveChangeRef.current?.(false)
      if (drag.kind === 'axis') {
        if (onDragCancelRef.current) {
          onDragCancelRef.current()
        } else if (onTransformPreviewRef.current) {
          onTransformPreviewRef.current(drag.initialTransform)
        } else {
          onTransformChangeRef.current(drag.initialTransform, drag.initialTransform)
        }
      } else if (drag.kind === 'camera' && drag.initialOrbit) {
        onOrbitChangeRef.current?.(drag.initialOrbit)
      }
      suppressPendingReleaseClick()
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [])

  useEffect(
    () => () => {
      const drag = dragRef.current
      if (!drag) return
      dragRef.current = null
      onDragActiveChangeRef.current?.(false)
      if (drag.kind === 'axis') {
        if (onDragCancelRef.current) {
          onDragCancelRef.current()
        } else if (onTransformPreviewRef.current) {
          onTransformPreviewRef.current(drag.initialTransform)
        } else {
          onTransformChangeRef.current(drag.initialTransform, drag.initialTransform)
        }
      } else if (drag.kind === 'camera' && drag.initialOrbit) {
        onOrbitChangeRef.current?.(drag.initialOrbit)
      }
      suppressPendingReleaseClick()
    },
    [],
  )

  const stopBubble = useCallback((e: { stopPropagation: () => void }) => {
    e.stopPropagation()
  }, [])

  if (!transform.is3d || !origin2d) {
    return null
  }

  const axes: readonly GizmoAxis3D[] = ['x', 'y', 'z']

  return (
    <svg
      data-testid="viewport-gizmo-3d"
      data-gizmo="3d"
      data-gizmo-mode={gizmoMode}
      data-view-preset={viewPreset}
      width={vw}
      height={vh}
      viewBox={`0 0 ${vw} ${vh}`}
      className="pointer-events-none absolute inset-0 select-none overflow-visible"
      onPointerDown={startCameraDrag}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      aria-label={t('scene3d.gizmos.overlayLabel')}
    >
      {gizmoMode === 'rotate'
        ? axes.map((axis) => {
            const pts = projectRotationRingPoints(
              viewProj,
              origin,
              axis,
              handleLength * 0.75,
              viewportSize,
            )
            if (pts.length < 3) return null
            const d = pts
              .map((p, i) => `${i === 0 ? 'M' : 'L'} ${p.x.toFixed(1)} ${p.y.toFixed(1)}`)
              .join(' ')
            const color = AXIS_COLORS[axis]
            const active = hoveredAxis === axis
            return (
              <g
                key={axis}
                data-gizmo="3d"
                onMouseDown={stopBubble}
                onClick={stopBubble}
              >
                <path
                  d={d}
                  fill="none"
                  stroke="transparent"
                  strokeWidth={14}
                  className="pointer-events-auto cursor-grab"
                  onPointerEnter={() => setHoveredAxis(axis)}
                  onPointerLeave={() => setHoveredAxis(null)}
                  onPointerDown={(e) => startAxisDrag(axis, e)}
                />
                <path
                  data-testid={`gizmo3d-rotate-${axis}`}
                  d={d}
                  fill="none"
                  stroke={color}
                  strokeWidth={active ? 3.5 : 2}
                  strokeOpacity={active ? 1 : 0.85}
                  className="pointer-events-auto cursor-grab"
                  onPointerEnter={() => setHoveredAxis(axis)}
                  onPointerLeave={() => setHoveredAxis(null)}
                  onPointerDown={(e) => startAxisDrag(axis, e)}
                />
              </g>
            )
          })
        : axes.map((axis) => {
            const tipWorld: Vec3 = vec3Add(origin, vec3Scale(axisUnitVector(axis), handleLength))
            const tip2d = projectPointToViewport(viewProj, tipWorld, viewportSize)
            if (!tip2d) return null
            const color = AXIS_COLORS[axis]
            const active = hoveredAxis === axis
            const dx = tip2d.x - origin2d.x
            const dy = tip2d.y - origin2d.y
            const angle = Math.atan2(dy, dx)
            const arrowSize = 9
            const ax1 = tip2d.x - arrowSize * Math.cos(angle - 0.45)
            const ay1 = tip2d.y - arrowSize * Math.sin(angle - 0.45)
            const ax2 = tip2d.x - arrowSize * Math.cos(angle + 0.45)
            const ay2 = tip2d.y - arrowSize * Math.sin(angle + 0.45)

            return (
              <g
                key={axis}
                data-testid={`gizmo3d-${gizmoMode}-${axis}`}
                data-gizmo="3d"
                className="pointer-events-auto cursor-pointer"
                onMouseDown={stopBubble}
                onClick={stopBubble}
                onPointerEnter={() => setHoveredAxis(axis)}
                onPointerLeave={() => setHoveredAxis(null)}
                onPointerDown={(e) => startAxisDrag(axis, e)}
              >
                <line
                  x1={origin2d.x}
                  y1={origin2d.y}
                  x2={tip2d.x}
                  y2={tip2d.y}
                  stroke="transparent"
                  strokeWidth={16}
                />
                <line
                  x1={origin2d.x}
                  y1={origin2d.y}
                  x2={tip2d.x}
                  y2={tip2d.y}
                  stroke={color}
                  strokeWidth={active ? 3.5 : 2.25}
                />
                {gizmoMode === 'translate' ? (
                  <polygon
                    points={`${tip2d.x},${tip2d.y} ${ax1},${ay1} ${ax2},${ay2}`}
                    fill={color}
                  />
                ) : (
                  <rect
                    x={tip2d.x - 4.5}
                    y={tip2d.y - 4.5}
                    width={9}
                    height={9}
                    fill={color}
                  />
                )}
                <text
                  x={tip2d.x + 8}
                  y={tip2d.y + 4}
                  fill={color}
                  fontSize="11"
                  fontWeight="700"
                >
                  {axis.toUpperCase()}
                </text>
              </g>
            )
          })}

      <circle
        data-testid="gizmo3d-origin"
        cx={origin2d.x}
        cy={origin2d.y}
        r={4.5}
        fill="#f8fafc"
        stroke="#0f172a"
        strokeWidth={1.5}
      />
    </svg>
  )
}
