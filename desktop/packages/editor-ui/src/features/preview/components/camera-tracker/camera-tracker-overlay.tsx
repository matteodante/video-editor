import { memo, useCallback, useEffect, useMemo, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import type { CoordinateParams } from '../../types/gizmo'
import { getEffectiveScale } from '../../utils/coordinate-transform'
import {
  CAMERA_TRACKER_OVERLAY_PADDING,
  buildProjectedBullseyeRing,
  colorForTrackPoint,
  findNearestCoplanarTriangle,
  findPoseAtFrame,
  overlayCanvasToProject,
  projectSolvePointsAtFrame,
  projectToOverlayCanvas,
  projectWorldPoint,
} from './camera-tracker-geometry'
import { useCameraTrackerStore } from './camera-tracker-store'
import type { CameraTrackerContextAction } from './camera-tracker-types'

export interface CameraTrackerOverlayProps {
  coordParams: CoordinateParams
  playerSize: { width: number; height: number }
  currentFrame: number
  onSelectGroundPoints?: (pointIds: number[]) => void
  onContextAction?: (action: CameraTrackerContextAction, pointIds: number[]) => void
}

const CONTEXT_ACTIONS: ReadonlyArray<{
  action: CameraTrackerContextAction
  labelKey: string
  testId: string
}> = [
  {
    action: 'setGroundPlane',
    labelKey: 'cameraTracker.contextMenu.setGroundPlane',
    testId: 'camera-tracker-action-set-ground-plane',
  },
  {
    action: 'createNullAndCamera',
    labelKey: 'cameraTracker.contextMenu.createNullAndCamera',
    testId: 'camera-tracker-action-create-null',
  },
  {
    action: 'createTextAndCamera',
    labelKey: 'cameraTracker.contextMenu.createTextAndCamera',
    testId: 'camera-tracker-action-create-text',
  },
  {
    action: 'createShadowCatcher',
    labelKey: 'cameraTracker.contextMenu.createShadowCatcher',
    testId: 'camera-tracker-action-create-shadow-catcher',
  },
]

export const CameraTrackerOverlay = memo(function CameraTrackerOverlay({
  coordParams,
  playerSize,
  currentFrame,
  onSelectGroundPoints,
  onContextAction,
}: CameraTrackerOverlayProps) {
  const { t } = useTranslation()
  const canvasRef = useRef<HTMLCanvasElement>(null)

  const isActive = useCameraTrackerStore((s) => s.isActive)
  const solve = useCameraTrackerStore((s) => s.solve)
  const groundPlane = useCameraTrackerStore((s) => s.groundPlane)
  const pointSize = useCameraTrackerStore((s) => s.pointSize)
  const colorMode = useCameraTrackerStore((s) => s.colorMode)
  const selectedPointIds = useCameraTrackerStore((s) => s.selectedPointIds)
  const hoveredTriangle = useCameraTrackerStore((s) => s.hoveredTriangle)
  const contextMenu = useCameraTrackerStore((s) => s.contextMenu)
  const setSelectedPointIds = useCameraTrackerStore((s) => s.setSelectedPointIds)
  const togglePointId = useCameraTrackerStore((s) => s.togglePointId)
  const setHoveredTriangle = useCameraTrackerStore((s) => s.setHoveredTriangle)
  const setContextMenu = useCameraTrackerStore((s) => s.setContextMenu)

  const scale = getEffectiveScale(coordParams)
  const scaleRef = useRef(scale)
  scaleRef.current = scale

  const visiblePoints = useMemo(() => {
    if (!solve) return []
    return projectSolvePointsAtFrame(solve, currentFrame)
  }, [solve, currentFrame])

  const visiblePointsRef = useRef(visiblePoints)
  visiblePointsRef.current = visiblePoints

  const draw = useCallback(() => {
    const canvas = canvasRef.current
    if (!canvas || !solve) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, canvas.width, canvas.height)

    let minDepth = Number.POSITIVE_INFINITY
    let maxDepth = Number.NEGATIVE_INFINITY
    for (const pt of visiblePoints) {
      if (pt.depth < minDepth) minDepth = pt.depth
      if (pt.depth > maxDepth) maxDepth = pt.depth
    }

    const selectedSet = new Set(selectedPointIds)

    // 1. Draw projected 3D track points colored by depth or reprojection error.
    for (const pt of visiblePoints) {
      const [cx, cy] = projectToOverlayCanvas(
        pt.screenPos,
        scale,
        CAMERA_TRACKER_OVERLAY_PADDING,
      )
      const color = colorForTrackPoint(pt, minDepth, maxDepth, colorMode)
      const r = pointSize

      ctx.save()
      ctx.strokeStyle = color
      ctx.lineWidth = selectedSet.has(pt.id) ? 2 : 1.25
      ctx.beginPath()
      ctx.moveTo(cx - r, cy)
      ctx.lineTo(cx + r, cy)
      ctx.moveTo(cx, cy - r)
      ctx.lineTo(cx, cy + r)
      ctx.stroke()

      if (selectedSet.has(pt.id)) {
        ctx.beginPath()
        ctx.arc(cx, cy, r + 3.5, 0, Math.PI * 2)
        ctx.strokeStyle = '#38bdf8'
        ctx.lineWidth = 2
        ctx.stroke()
      }
      ctx.restore()
    }

    // 2. Draw hovered coplanar triangle + perspective-foreshortened bullseye target.
    if (hoveredTriangle) {
      const [p0, p1, p2] = hoveredTriangle.screenTriangle
      const c0 = projectToOverlayCanvas(p0, scale, CAMERA_TRACKER_OVERLAY_PADDING)
      const c1 = projectToOverlayCanvas(p1, scale, CAMERA_TRACKER_OVERLAY_PADDING)
      const c2 = projectToOverlayCanvas(p2, scale, CAMERA_TRACKER_OVERLAY_PADDING)
      const center = projectToOverlayCanvas(
        hoveredTriangle.centroid2d,
        scale,
        CAMERA_TRACKER_OVERLAY_PADDING,
      )

      ctx.save()
      ctx.beginPath()
      ctx.moveTo(c0[0], c0[1])
      ctx.lineTo(c1[0], c1[1])
      ctx.lineTo(c2[0], c2[1])
      ctx.closePath()
      ctx.fillStyle = 'rgba(239, 68, 68, 0.14)'
      ctx.fill()
      ctx.strokeStyle = 'rgba(248, 113, 113, 0.85)'
      ctx.lineWidth = 1.5
      ctx.stroke()

      const pose = findPoseAtFrame(solve, currentFrame)
      const approxDepth =
        visiblePoints.find((pt) => pt.id === hoveredTriangle.pointIds[0])?.depth ?? 100
      const baseRadiusWorld = Math.max(approxDepth * 0.045, 0.08)

      for (const [mult, stroke] of [
        [1.0, '#ef4444'],
        [0.65, '#ffffff'],
        [0.32, '#ef4444'],
      ] as const) {
        const ring = pose
          ? buildProjectedBullseyeRing(
              pose,
              hoveredTriangle.planeCenter3d,
              hoveredTriangle.normal3d,
              baseRadiusWorld * mult,
              solve.focalLengthPx,
              solve.principalPoint,
              24,
            )
          : []
        if (ring.length >= 6) {
          ctx.beginPath()
          const first = projectToOverlayCanvas(ring[0]!, scale, CAMERA_TRACKER_OVERLAY_PADDING)
          ctx.moveTo(first[0], first[1])
          for (let i = 1; i < ring.length; i++) {
            const pt = projectToOverlayCanvas(ring[i]!, scale, CAMERA_TRACKER_OVERLAY_PADDING)
            ctx.lineTo(pt[0], pt[1])
          }
          ctx.closePath()
          ctx.strokeStyle = stroke
          ctx.lineWidth = 2
          ctx.stroke()
        } else {
          ctx.beginPath()
          ctx.arc(center[0], center[1], 18 * mult, 0, Math.PI * 2)
          ctx.strokeStyle = stroke
          ctx.lineWidth = 2
          ctx.stroke()
        }
      }

      ctx.beginPath()
      ctx.arc(center[0], center[1], 2.5, 0, Math.PI * 2)
      ctx.fillStyle = '#ffffff'
      ctx.fill()
      ctx.restore()
    }

    // 3. Draw aligned ground-plane origin axis triad when a ground plane is active.
    if (groundPlane) {
      const pose = findPoseAtFrame(solve, currentFrame)
      if (pose) {
        const o = projectWorldPoint(pose, [0, 0, 0], solve.focalLengthPx, solve.principalPoint)
        if (o) {
          const oc = projectToOverlayCanvas(o.screenPos, scale, CAMERA_TRACKER_OVERLAY_PADDING)
          const axisLen = Math.max(o.depth * 0.12, 1.0)
          const axes: ReadonlyArray<[[number, number, number], string]> = [
            [[axisLen, 0, 0], '#ef4444'],
            [[0, -axisLen, 0], '#22c55e'],
            [[0, 0, axisLen], '#3b82f6'],
          ]
          ctx.save()
          ctx.lineWidth = 2.25
          for (const [tip, color] of axes) {
            const tp = projectWorldPoint(pose, tip, solve.focalLengthPx, solve.principalPoint)
            if (!tp) continue
            const tc = projectToOverlayCanvas(tp.screenPos, scale, CAMERA_TRACKER_OVERLAY_PADDING)
            ctx.beginPath()
            ctx.moveTo(oc[0], oc[1])
            ctx.lineTo(tc[0], tc[1])
            ctx.strokeStyle = color
            ctx.stroke()
          }
          ctx.restore()
        }
      }
    }
  }, [
    colorMode,
    currentFrame,
    groundPlane,
    hoveredTriangle,
    pointSize,
    scale,
    selectedPointIds,
    solve,
    visiblePoints,
  ])

  useEffect(() => {
    if (!isActive || !solve) return
    const canvas = canvasRef.current
    if (!canvas) return
    const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
    const w = Math.round((playerSize.width + CAMERA_TRACKER_OVERLAY_PADDING * 2) * dpr)
    const h = Math.round((playerSize.height + CAMERA_TRACKER_OVERLAY_PADDING * 2) * dpr)
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w
      canvas.height = h
    }
    draw()
  }, [draw, isActive, playerSize.height, playerSize.width, solve])

  const handlePointerMove = useCallback(
    (e: React.PointerEvent<HTMLCanvasElement>) => {
      const rect = canvasRef.current?.getBoundingClientRect()
      if (!rect) return
      const projPt = overlayCanvasToProject(
        [e.clientX - rect.left, e.clientY - rect.top],
        scaleRef.current,
        CAMERA_TRACKER_OVERLAY_PADDING,
      )
      const tri = findNearestCoplanarTriangle(projPt, visiblePointsRef.current)
      setHoveredTriangle(tri)
    },
    [setHoveredTriangle],
  )

  const handlePointerLeave = useCallback(() => {
    setHoveredTriangle(null)
  }, [setHoveredTriangle])

  const handleClick = useCallback(
    (e: React.MouseEvent<HTMLCanvasElement>) => {
      e.stopPropagation()
      setContextMenu(null)
      const rect = canvasRef.current?.getBoundingClientRect()
      if (!rect) return
      const projPt = overlayCanvasToProject(
        [e.clientX - rect.left, e.clientY - rect.top],
        scaleRef.current,
        CAMERA_TRACKER_OVERLAY_PADDING,
      )
      if (e.shiftKey) {
        let nearestId: number | null = null
        let bestDist = 18
        for (const pt of visiblePointsRef.current) {
          const d = Math.hypot(pt.screenPos[0] - projPt[0], pt.screenPos[1] - projPt[1])
          if (d < bestDist) {
            bestDist = d
            nearestId = pt.id
          }
        }
        if (nearestId !== null) {
          togglePointId(nearestId)
          return
        }
      }
      const tri = findNearestCoplanarTriangle(projPt, visiblePointsRef.current)
      if (tri) {
        const ids = [...tri.pointIds]
        setSelectedPointIds(ids)
        onSelectGroundPoints?.(ids)
      }
    },
    [onSelectGroundPoints, setContextMenu, setSelectedPointIds, togglePointId],
  )

  const handleContextMenu = useCallback(
    (e: React.MouseEvent<HTMLCanvasElement>) => {
      e.preventDefault()
      e.stopPropagation()
      const rect = canvasRef.current?.getBoundingClientRect()
      if (!rect) return
      const localX = e.clientX - rect.left
      const localY = e.clientY - rect.top
      const projPt = overlayCanvasToProject(
        [localX, localY],
        scaleRef.current,
        CAMERA_TRACKER_OVERLAY_PADDING,
      )
      const state = useCameraTrackerStore.getState()
      if (state.selectedPointIds.length < 3) {
        const tri = findNearestCoplanarTriangle(projPt, visiblePointsRef.current)
        if (tri) {
          setSelectedPointIds([...tri.pointIds])
        }
      }
      setContextMenu({ x: localX, y: localY })
    },
    [setContextMenu, setSelectedPointIds],
  )

  const triggerContextAction = useCallback(
    (action: CameraTrackerContextAction) => {
      const ids = useCameraTrackerStore.getState().selectedPointIds
      setContextMenu(null)
      onContextAction?.(action, ids)
    },
    [onContextAction, setContextMenu],
  )

  if (!isActive || !solve) return null

  return (
    <div
      data-testid="camera-tracker-overlay-root"
      className="absolute z-20"
      style={{
        top: -CAMERA_TRACKER_OVERLAY_PADDING,
        left: -CAMERA_TRACKER_OVERLAY_PADDING,
        width: playerSize.width + CAMERA_TRACKER_OVERLAY_PADDING * 2,
        height: playerSize.height + CAMERA_TRACKER_OVERLAY_PADDING * 2,
      }}
    >
      <canvas
        ref={canvasRef}
        data-testid="camera-tracker-viewport-overlay"
        className="h-full w-full cursor-crosshair"
        onPointerMove={handlePointerMove}
        onPointerLeave={handlePointerLeave}
        onClick={handleClick}
        onContextMenu={handleContextMenu}
      />

      {contextMenu && (
        <div
          role="menu"
          data-testid="camera-tracker-context-menu"
          className="absolute z-30 min-w-52 rounded-md border border-border bg-popover p-1 text-xs shadow-xl"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onClick={(e) => e.stopPropagation()}
        >
          {CONTEXT_ACTIONS.map(({ action, labelKey, testId }) => (
            <button
              key={action}
              type="button"
              role="menuitem"
              data-testid={testId}
              disabled={selectedPointIds.length < 3}
              className="flex w-full items-center rounded px-2.5 py-1.5 text-left text-popover-foreground hover:bg-accent disabled:opacity-45"
              onClick={() => triggerContextAction(action)}
            >
              {t(labelKey)}
            </button>
          ))}
        </div>
      )}
    </div>
  )
})
