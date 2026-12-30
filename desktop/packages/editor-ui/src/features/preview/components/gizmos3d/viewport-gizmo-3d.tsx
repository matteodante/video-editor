import { useCallback, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { useTranslation } from 'react-i18next'
import {
  END_ON_PX,
  axisUnitVector,
  computeGizmoAxisDelta,
  pixelsPerUnit,
  projectPointToViewport,
  projectRotationRingPoints,
  rotationDrag,
  vec3Add,
  vec3Scale,
  type CameraViewPreset,
  type GizmoAxis3D,
  type GizmoMode3D,
  type Mat4,
  type Transform3DState,
  type Vec3,
} from './math3d'
import { useSceneGesture, type Gesture } from './scene-edit'

const AXIS_COLORS: Record<GizmoAxis3D, string> = {
  x: '#ef4444',
  y: '#22c55e',
  z: '#3b82f6',
}

const AXES: readonly GizmoAxis3D[] = ['x', 'y', 'z']

/** The handles stay this long however far the object is. */
const HANDLE_PX = 88

/** An axis that points at the person is a ring, wide enough to leave the middle free. */
const END_ON_RADIUS = 17

/** What the handles move, in the space `viewProj` starts from. */
export type GizmoPose = Pick<Transform3DState, 'position' | 'rotation' | 'scale'>

export interface ViewportGizmo3DProps {
  viewportSize: readonly [number, number]
  viewPreset: CameraViewPreset
  gizmoMode: GizmoMode3D
  /** From the engine: takes the space of `pose.position` to clip space. */
  viewProj: Mat4
  pose: GizmoPose
  /** The gesture of a drag. `poseAt` tells the pose for a distance from the press. */
  beginDrag: (poseAt: (dx: number, dy: number) => GizmoPose) => Gesture
}

export function ViewportGizmo3D({
  viewportSize,
  viewPreset,
  gizmoMode,
  viewProj,
  pose,
  beginDrag,
}: ViewportGizmo3DProps) {
  const { t } = useTranslation()
  const [hoveredAxis, setHoveredAxis] = useState<GizmoAxis3D | null>(null)
  const startGesture = useSceneGesture()

  const [vw, vh] = viewportSize
  const origin = pose.position
  const origin2d = projectPointToViewport(viewProj, origin, viewportSize)
  // Reserve room for the tool bar over a centred object, even in a short monitor.
  const lengthPx = Math.max(32, Math.min(HANDLE_PX, vh / 2 - 43, vw / 2 - 16))
  const handleLength = lengthPx / Math.max(pixelsPerUnit(viewProj, origin, vw), 1e-6)

  const poseAfter = (
    axis: GizmoAxis3D,
    dx: number,
    dy: number,
    angle: ((dx: number, dy: number) => number) | null,
  ): GizmoPose => {
    const idx = axis === 'x' ? 0 : axis === 'y' ? 1 : 2
    const change = (value: Vec3, to: (from: number) => number): Vec3 => {
      const next: [number, number, number] = [value[0], value[1], value[2]]
      next[idx] = to(next[idx])
      return next
    }
    if (angle) {
      return { ...pose, rotation: change(pose.rotation, (from) => from + angle(dx, dy)) }
    }
    const delta = computeGizmoAxisDelta(
      viewProj,
      origin,
      axis,
      [dx, dy],
      viewportSize,
      handleLength,
    )
    return gizmoMode === 'translate'
      ? { ...pose, position: change(origin, (from) => from + delta) }
      : // The length of the handle more makes the layer twice as large.
        { ...pose, scale: change(pose.scale, (from) => Math.max(1, from * (1 + delta / handleLength))) }
  }

  const startAxisDrag = (axis: GizmoAxis3D, event: ReactPointerEvent<SVGElement>) => {
    if (event.button !== 0) return
    event.stopPropagation()
    event.preventDefault()
    const box = event.currentTarget.ownerSVGElement?.getBoundingClientRect()
    const angle = gizmoMode === 'rotate' && box && origin2d
      ? rotationDrag(
          viewProj, axis, origin, viewportSize,
          event.clientX - box.left - origin2d.x, event.clientY - box.top - origin2d.y,
        )
      : null
    startGesture(
      event.nativeEvent,
      beginDrag((dx, dy) => poseAfter(axis, dx, dy, angle)),
    )
  }

  const stopBubble = useCallback((e: { stopPropagation: () => void }) => {
    e.stopPropagation()
  }, [])

  if (!origin2d) return null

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
      aria-label={t('scene3d.gizmos.overlayLabel')}
    >
      {gizmoMode === 'rotate'
        ? AXES.map((axis) => {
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
                  className="pointer-events-auto touch-none cursor-grab active:cursor-grabbing"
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
                  className="pointer-events-auto touch-none cursor-grab active:cursor-grabbing"
                  onPointerEnter={() => setHoveredAxis(axis)}
                  onPointerLeave={() => setHoveredAxis(null)}
                  onPointerDown={(e) => startAxisDrag(axis, e)}
                />
              </g>
            )
          })
        : AXES.map((axis) => {
            const tipWorld: Vec3 = vec3Add(origin, vec3Scale(axisUnitVector(axis), handleLength))
            const tip2d = projectPointToViewport(viewProj, tipWorld, viewportSize)
            if (!tip2d) return null
            const color = AXIS_COLORS[axis]
            const active = hoveredAxis === axis
            const dx = tip2d.x - origin2d.x
            const dy = tip2d.y - origin2d.y
            const isEndOn = Math.hypot(dx, dy) < END_ON_PX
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
                className="pointer-events-auto touch-none cursor-grab active:cursor-grabbing"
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
                {isEndOn ? (
                  <>
                    <circle
                      cx={origin2d.x}
                      cy={origin2d.y}
                      r={END_ON_RADIUS}
                      fill="none"
                      stroke="transparent"
                      strokeWidth={12}
                    />
                    <circle
                      cx={origin2d.x}
                      cy={origin2d.y}
                      r={END_ON_RADIUS}
                      fill="none"
                      stroke={color}
                      strokeWidth={active ? 3.5 : 2.25}
                    />
                  </>
                ) : gizmoMode === 'translate' ? (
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
                  x={tip2d.x + (isEndOn ? END_ON_RADIUS : 8)}
                  y={tip2d.y + (isEndOn ? END_ON_RADIUS + 4 : 4)}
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
