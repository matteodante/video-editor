import { memo, useCallback, useEffect, useRef } from 'react'
import type { CoordinateParams } from '../../types/gizmo'
import { getEffectiveScale } from '../../utils/coordinate-transform'
import {
  TRACKER_OVERLAY_PADDING,
  canvasToProject,
  hitTestPlanarQuad,
  hitTestPointBox,
  perspectiveGridLines,
  projectToCanvas,
} from './tracker-geometry'
import { useTrackerStore } from './tracker-store'
import {
  PLANAR_CORNER_KEYS,
  type PlanarCornerKey,
  type PlanarQuad,
  type PointTrackBox,
} from './tracker-types'

export interface TrackerOverlayProps {
  coordParams: CoordinateParams
  playerSize: { width: number; height: number }
}

type DragTarget =
  | { kind: 'point'; which: 'A' | 'B'; part: 'center' | 'pattern' | 'search'; startBox: PointTrackBox; startPt: [number, number] }
  | { kind: 'planar-corner'; corner: PlanarCornerKey }
  | { kind: 'planar-body'; startQuad: PlanarQuad; startPt: [number, number] }
  | null

const CORNER_LABELS: Record<PlanarCornerKey, string> = {
  topLeft: 'TL',
  topRight: 'TR',
  bottomRight: 'BR',
  bottomLeft: 'BL',
}

function drawPointBox(
  ctx: CanvasRenderingContext2D,
  box: PointTrackBox,
  scale: number,
  color: string,
  label: string,
): void {
  const [cx, cy] = projectToCanvas(box.center, scale, TRACKER_OVERLAY_PADDING)
  const pr = box.patternRadius * scale
  const sr = box.searchRadius * scale

  // Outer search region (dashed)
  ctx.save()
  ctx.strokeStyle = 'rgba(251, 191, 36, 0.85)'
  ctx.lineWidth = 1.25
  ctx.setLineDash([5, 4])
  ctx.strokeRect(cx - sr, cy - sr, sr * 2, sr * 2)
  ctx.setLineDash([])

  // Search box corner resize handles
  ctx.fillStyle = '#fbbf24'
  for (const [sx, sy] of [
    [cx - sr, cy - sr],
    [cx + sr, cy - sr],
    [cx + sr, cy + sr],
    [cx - sr, cy + sr],
  ]) {
    ctx.fillRect(sx! - 3, sy! - 3, 6, 6)
  }

  // Inner pattern box (solid)
  ctx.strokeStyle = color
  ctx.lineWidth = 1.75
  ctx.strokeRect(cx - pr, cy - pr, pr * 2, pr * 2)

  // Pattern corner handles
  ctx.fillStyle = color
  for (const [px, py] of [
    [cx - pr, cy - pr],
    [cx + pr, cy - pr],
    [cx + pr, cy + pr],
    [cx - pr, cy + pr],
  ]) {
    ctx.fillRect(px! - 2.5, py! - 2.5, 5, 5)
  }

  // Sub-pixel crosshair
  ctx.beginPath()
  ctx.moveTo(cx - 8, cy)
  ctx.lineTo(cx + 8, cy)
  ctx.moveTo(cx, cy - 8)
  ctx.lineTo(cx, cy + 8)
  ctx.strokeStyle = color
  ctx.lineWidth = 1.5
  ctx.stroke()

  ctx.fillStyle = color
  ctx.font = '10px monospace'
  ctx.textAlign = 'left'
  ctx.fillText(label, cx + pr + 4, cy - pr - 4)
  ctx.restore()
}

function drawPlanarQuad(
  ctx: CanvasRenderingContext2D,
  quad: PlanarQuad,
  scale: number,
  showGrid: boolean,
  accent: string,
): void {
  const pts = PLANAR_CORNER_KEYS.map((k) => projectToCanvas(quad[k], scale, TRACKER_OVERLAY_PADDING))

  ctx.save()
  // Projective perspective grid inside quad
  if (showGrid) {
    const grid = perspectiveGridLines(quad, 4)
    ctx.beginPath()
    for (const [a, b] of grid) {
      const ca = projectToCanvas(a, scale, TRACKER_OVERLAY_PADDING)
      const cb = projectToCanvas(b, scale, TRACKER_OVERLAY_PADDING)
      ctx.moveTo(ca[0], ca[1])
      ctx.lineTo(cb[0], cb[1])
    }
    ctx.strokeStyle = 'rgba(34, 211, 238, 0.35)'
    ctx.lineWidth = 1
    ctx.stroke()
  }

  // Quad perimeter
  ctx.beginPath()
  ctx.moveTo(pts[0]![0], pts[0]![1])
  ctx.lineTo(pts[1]![0], pts[1]![1])
  ctx.lineTo(pts[2]![0], pts[2]![1])
  ctx.lineTo(pts[3]![0], pts[3]![1])
  ctx.closePath()
  ctx.fillStyle = 'rgba(34, 211, 238, 0.08)'
  ctx.fill()
  ctx.strokeStyle = accent
  ctx.lineWidth = 2
  ctx.stroke()

  // Corner handles
  for (let i = 0; i < PLANAR_CORNER_KEYS.length; i++) {
    const key = PLANAR_CORNER_KEYS[i]!
    const [cx, cy] = pts[i]!
    ctx.beginPath()
    ctx.arc(cx, cy, 6, 0, Math.PI * 2)
    ctx.fillStyle = '#0f172a'
    ctx.fill()
    ctx.strokeStyle = accent
    ctx.lineWidth = 2
    ctx.stroke()

    ctx.fillStyle = accent
    ctx.font = '10px monospace'
    ctx.textAlign = 'center'
    ctx.fillText(CORNER_LABELS[key], cx, cy - 10)
  }
  ctx.restore()
}

export const TrackerOverlay = memo(function TrackerOverlay({
  coordParams,
  playerSize,
}: TrackerOverlayProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const dragRef = useRef<DragTarget>(null)

  const isActive = useTrackerStore((s) => s.isActive)
  const mode = useTrackerStore((s) => s.mode)
  const pointA = useTrackerStore((s) => s.pointA)
  const pointB = useTrackerStore((s) => s.pointB)
  const planarQuad = useTrackerStore((s) => s.planarQuad)
  const showPerspectiveGrid = useTrackerStore((s) => s.showPerspectiveGrid)

  const scale = getEffectiveScale(coordParams)
  const scaleRef = useRef(scale)
  scaleRef.current = scale
  const projectSizeRef = useRef(coordParams.projectSize)
  projectSizeRef.current = coordParams.projectSize

  const draw = useCallback(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, canvas.width, canvas.height)

    if (mode === 'point' || mode === 'two-point') {
      drawPointBox(ctx, pointA, scale, '#22d3ee', 'P1')
      if (mode === 'two-point') {
        drawPointBox(ctx, pointB, scale, '#a78bfa', 'P2')
        const a = projectToCanvas(pointA.center, scale, TRACKER_OVERLAY_PADDING)
        const b = projectToCanvas(pointB.center, scale, TRACKER_OVERLAY_PADDING)
        ctx.save()
        ctx.beginPath()
        ctx.moveTo(a[0], a[1])
        ctx.lineTo(b[0], b[1])
        ctx.strokeStyle = 'rgba(167, 139, 250, 0.7)'
        ctx.setLineDash([4, 4])
        ctx.lineWidth = 1.5
        ctx.stroke()
        ctx.restore()
      }
    } else {
      const accent = mode === 'mask' ? '#f472b6' : '#22d3ee'
      drawPlanarQuad(ctx, planarQuad, scale, showPerspectiveGrid, accent)
    }
  }, [mode, planarQuad, pointA, pointB, scale, showPerspectiveGrid])

  useEffect(() => {
    if (!isActive) return
    const canvas = canvasRef.current
    if (!canvas) return
    const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
    const w = Math.round((playerSize.width + TRACKER_OVERLAY_PADDING * 2) * dpr)
    const h = Math.round((playerSize.height + TRACKER_OVERLAY_PADDING * 2) * dpr)
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w
      canvas.height = h
    }
    draw()
  }, [draw, isActive, playerSize.height, playerSize.width])

  const handlePointerDown = useCallback((e: React.PointerEvent<HTMLCanvasElement>) => {
    const rect = canvasRef.current?.getBoundingClientRect()
    if (!rect) return
    const px = e.clientX - rect.left
    const py = e.clientY - rect.top
    const sc = scaleRef.current
    const state = useTrackerStore.getState()
    const projPt = canvasToProject([px, py], sc, TRACKER_OVERLAY_PADDING)

    if (state.mode === 'point' || state.mode === 'two-point') {
      const hitA = hitTestPointBox(px, py, state.pointA, sc, TRACKER_OVERLAY_PADDING)
      if (hitA) {
        dragRef.current = {
          kind: 'point',
          which: 'A',
          part: hitA,
          startBox: state.pointA,
          startPt: projPt,
        }
      } else if (state.mode === 'two-point') {
        const hitB = hitTestPointBox(px, py, state.pointB, sc, TRACKER_OVERLAY_PADDING)
        if (hitB) {
          dragRef.current = {
            kind: 'point',
            which: 'B',
            part: hitB,
            startBox: state.pointB,
            startPt: projPt,
          }
        }
      }
    } else {
      const hit = hitTestPlanarQuad(px, py, state.planarQuad, sc, TRACKER_OVERLAY_PADDING)
      if (hit === 'body') {
        dragRef.current = {
          kind: 'planar-body',
          startQuad: state.planarQuad,
          startPt: projPt,
        }
      } else if (hit) {
        dragRef.current = { kind: 'planar-corner', corner: hit }
      }
    }

    if (dragRef.current) {
      e.stopPropagation()
      e.preventDefault()
      canvasRef.current?.setPointerCapture(e.pointerId)
    }
  }, [])

  const handlePointerMove = useCallback((e: React.PointerEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current
    if (!drag) return
    const rect = canvasRef.current?.getBoundingClientRect()
    if (!rect) return
    const px = e.clientX - rect.left
    const py = e.clientY - rect.top
    const sc = scaleRef.current
    const projPt = canvasToProject([px, py], sc, TRACKER_OVERLAY_PADDING)
    const projSize = projectSizeRef.current
    const store = useTrackerStore.getState()

    if (drag.kind === 'point') {
      const updater = drag.which === 'A' ? store.setPointA : store.setPointB
      if (drag.part === 'center') {
        const dx = projPt[0] - drag.startPt[0]
        const dy = projPt[1] - drag.startPt[1]
        updater(
          {
            ...drag.startBox,
            center: [drag.startBox.center[0] + dx, drag.startBox.center[1] + dy],
          },
          projSize,
        )
      } else {
        const dist = Math.max(
          Math.abs(projPt[0] - drag.startBox.center[0]),
          Math.abs(projPt[1] - drag.startBox.center[1]),
        )
        updater(
          drag.part === 'pattern'
            ? { ...drag.startBox, patternRadius: Math.round(dist) }
            : { ...drag.startBox, searchRadius: Math.round(dist) },
          projSize,
        )
      }
    } else if (drag.kind === 'planar-corner') {
      store.setPlanarCorner(drag.corner, [
        Math.max(0, Math.min(projSize.width, Math.round(projPt[0] * 10) / 10)),
        Math.max(0, Math.min(projSize.height, Math.round(projPt[1] * 10) / 10)),
      ])
    } else if (drag.kind === 'planar-body') {
      const dx = projPt[0] - drag.startPt[0]
      const dy = projPt[1] - drag.startPt[1]
      const moved: PlanarQuad = {
        topLeft: [drag.startQuad.topLeft[0] + dx, drag.startQuad.topLeft[1] + dy],
        topRight: [drag.startQuad.topRight[0] + dx, drag.startQuad.topRight[1] + dy],
        bottomRight: [drag.startQuad.bottomRight[0] + dx, drag.startQuad.bottomRight[1] + dy],
        bottomLeft: [drag.startQuad.bottomLeft[0] + dx, drag.startQuad.bottomLeft[1] + dy],
      }
      store.setPlanarQuad(moved)
    }
  }, [])

  const handlePointerUp = useCallback((e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!dragRef.current) return
    dragRef.current = null
    e.stopPropagation()
    canvasRef.current?.releasePointerCapture(e.pointerId)
  }, [])

  if (!isActive) return null

  return (
    <canvas
      ref={canvasRef}
      data-testid="tracker-viewport-overlay"
      className="absolute z-20"
      style={{
        top: -TRACKER_OVERLAY_PADDING,
        left: -TRACKER_OVERLAY_PADDING,
        width: playerSize.width + TRACKER_OVERLAY_PADDING * 2,
        height: playerSize.height + TRACKER_OVERLAY_PADDING * 2,
        pointerEvents: 'auto',
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onClick={(e) => e.stopPropagation()}
    />
  )
})
