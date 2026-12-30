import { memo, useCallback, useEffect, useRef, useState, type PointerEvent } from 'react'
import { useEditedTargetChange } from '@/shared/ui/property-controls/pending-drafts'
import { onPropertyDragCancelled } from '@/shared/ui/property-controls/use-property-drag'
import type { CoordinateParams } from '../../types/gizmo'
import { getEffectiveScale } from '../../utils/coordinate-transform'
import {
  PUPPET_OVERLAY_PADDING,
  canvasToProject,
  extractWireframeEdges,
  hitTestBezierHandle,
  hitTestPuppetPin,
  normalizedToProject,
  projectToCanvas,
  projectToNormalized,
} from './puppet-geometry'
import { usePuppetWarpStore } from './puppet-store'
import {
  BEZIER_HANDLE_KEYS,
  type BezierHandleKey,
  type BezierWarpState,
  type PuppetMeshPreview,
  type PuppetPinItem,
  type PuppetPinKind,
} from './puppet-types'

export interface PuppetOverlayProps {
  coordParams: CoordinateParams
  playerSize: { width: number; height: number }
  onPinCommit?: (pins: PuppetPinItem[]) => void
  onBezierCommit?: (bezier: BezierWarpState) => void
  onLiquifyStrokeCommit?: (points: [number, number][]) => void
}

type Point = [number, number]
type DragState = {
  pointerId: number
  start: Point
  canvas: HTMLCanvasElement
} & (
  | { kind: 'pin'; pinId: string; origin: Point; created: boolean }
  | { kind: 'bezier'; handle: BezierHandleKey; origin: Point }
  | { kind: 'liquify'; points: Point[] }
)

function pointerPoint(e: PointerEvent<HTMLCanvasElement>): Point {
  const rect = e.currentTarget.getBoundingClientRect()
  return [e.clientX - rect.left, e.clientY - rect.top]
}

function releasePointer({ canvas, pointerId }: DragState) {
  if (canvas.hasPointerCapture(pointerId)) canvas.releasePointerCapture(pointerId)
}

const PIN_COLORS: Record<PuppetPinKind, string> = {
  position: '#facc15',
  bend: '#38bdf8',
  starch: '#e879f9',
  overlap: '#34d399',
}

function drawMeshWireframe(
  ctx: CanvasRenderingContext2D,
  mesh: PuppetMeshPreview,
  scale: number,
): void {
  const edges = extractWireframeEdges(mesh)
  ctx.save()
  ctx.beginPath()
  for (const [a, b] of edges) {
    const va = mesh.vertices[a]
    const vb = mesh.vertices[b]
    if (!va || !vb) continue
    const ca = projectToCanvas(va, scale, PUPPET_OVERLAY_PADDING)
    const cb = projectToCanvas(vb, scale, PUPPET_OVERLAY_PADDING)
    ctx.moveTo(ca[0], ca[1])
    ctx.lineTo(cb[0], cb[1])
  }
  ctx.strokeStyle = 'rgba(250, 204, 21, 0.35)'
  ctx.lineWidth = 1
  ctx.stroke()
  ctx.restore()
}

function drawPuppetPin(
  ctx: CanvasRenderingContext2D,
  pin: PuppetPinItem,
  selected: boolean,
  scale: number,
): void {
  const color = PIN_COLORS[pin.kind]
  const displayPos = pin.kind === 'position' ? pin.targetPos : pin.restPos
  const [cx, cy] = projectToCanvas(displayPos, scale, PUPPET_OVERLAY_PADDING)

  ctx.save()
  if (pin.kind === 'position') {
    const [rx, ry] = projectToCanvas(pin.restPos, scale, PUPPET_OVERLAY_PADDING)
    if (Math.hypot(cx - rx, cy - ry) > 1.5) {
      ctx.beginPath()
      ctx.moveTo(rx, ry)
      ctx.lineTo(cx, cy)
      ctx.strokeStyle = 'rgba(250, 204, 21, 0.45)'
      ctx.setLineDash([3, 3])
      ctx.stroke()
      ctx.setLineDash([])
    }
  }

  if (pin.kind === 'starch' || pin.kind === 'overlap') {
    const extent = (pin.kind === 'starch' ? pin.starchExtent : pin.overlapExtent) * scale
    ctx.beginPath()
    ctx.arc(cx, cy, Math.max(8, extent), 0, Math.PI * 2)
    ctx.strokeStyle = selected ? color : `${color}55`
    ctx.lineWidth = 1
    ctx.setLineDash([4, 4])
    ctx.stroke()
    ctx.setLineDash([])
  }

  ctx.fillStyle = color
  ctx.strokeStyle = selected ? '#ffffff' : '#09090b'
  ctx.lineWidth = selected ? 2.5 : 1.5

  if (pin.kind === 'starch') {
    ctx.beginPath()
    ctx.moveTo(cx, cy - 7)
    ctx.lineTo(cx + 7, cy)
    ctx.lineTo(cx, cy + 7)
    ctx.lineTo(cx - 7, cy)
    ctx.closePath()
    ctx.fill()
    ctx.stroke()
  } else if (pin.kind === 'overlap') {
    ctx.fillRect(cx - 6, cy - 6, 12, 12)
    ctx.strokeRect(cx - 6, cy - 6, 12, 12)
  } else {
    ctx.beginPath()
    ctx.arc(cx, cy, selected ? 7 : 5.5, 0, Math.PI * 2)
    ctx.fill()
    ctx.stroke()
    if (pin.kind === 'bend') {
      const rad = (pin.rotationDeg * Math.PI) / 180
      ctx.beginPath()
      ctx.moveTo(cx, cy)
      ctx.lineTo(cx + Math.cos(rad) * 14, cy + Math.sin(rad) * 14)
      ctx.strokeStyle = color
      ctx.lineWidth = 2
      ctx.stroke()
    }
  }

  ctx.fillStyle = '#f8fafc'
  ctx.font = '10px monospace'
  ctx.textAlign = 'left'
  ctx.fillText(pin.name, cx + 10, cy - 8)
  ctx.restore()
}

function drawBezierHandles(
  ctx: CanvasRenderingContext2D,
  bezier: BezierWarpState,
  projectSize: { width: number; height: number },
  scale: number,
): void {
  const toCanvas = (key: BezierHandleKey) =>
    projectToCanvas(normalizedToProject(bezier[key], projectSize), scale, PUPPET_OVERLAY_PADDING)

  const tangentPairs: [BezierHandleKey, BezierHandleKey][] = [
    ['topLeft', 'topTangentLeft'],
    ['topRight', 'topTangentRight'],
    ['topRight', 'rightTangentTop'],
    ['bottomRight', 'rightTangentBottom'],
    ['bottomRight', 'bottomTangentRight'],
    ['bottomLeft', 'bottomTangentLeft'],
    ['bottomLeft', 'leftTangentBottom'],
    ['topLeft', 'leftTangentTop'],
  ]

  ctx.save()
  ctx.strokeStyle = 'rgba(56, 189, 248, 0.7)'
  ctx.lineWidth = 1.25
  for (const [corner, tangent] of tangentPairs) {
    const a = toCanvas(corner)
    const b = toCanvas(tangent)
    ctx.beginPath()
    ctx.moveTo(a[0], a[1])
    ctx.lineTo(b[0], b[1])
    ctx.stroke()
  }

  for (const key of BEZIER_HANDLE_KEYS) {
    const [x, y] = toCanvas(key)
    const isCorner =
      key === 'topLeft' || key === 'topRight' || key === 'bottomRight' || key === 'bottomLeft'
    ctx.fillStyle = isCorner ? '#38bdf8' : '#f8fafc'
    ctx.strokeStyle = '#0f172a'
    ctx.lineWidth = 1.5
    ctx.beginPath()
    ctx.arc(x, y, isCorner ? 5.5 : 4, 0, Math.PI * 2)
    ctx.fill()
    ctx.stroke()
  }
  ctx.restore()
}

export const PuppetOverlay = memo(function PuppetOverlay({
  coordParams,
  playerSize,
  onPinCommit,
  onBezierCommit,
  onLiquifyStrokeCommit,
}: PuppetOverlayProps) {
  const isActive = usePuppetWarpStore((s) => s.isActive)
  const toolMode = usePuppetWarpStore((s) => s.toolMode)
  const pins = usePuppetWarpStore((s) => s.pins)
  const selectedPinId = usePuppetWarpStore((s) => s.selectedPinId)
  const meshSettings = usePuppetWarpStore((s) => s.meshSettings)
  const meshPreview = usePuppetWarpStore((s) => s.meshPreview)
  const bezierWarp = usePuppetWarpStore((s) => s.bezierWarp)
  const liquifySettings = usePuppetWarpStore((s) => s.liquifySettings)

  // The store replaces this map when the layer is rehydrated, including undo/redo.
  const effectIds = usePuppetWarpStore((s) => s.effectIdsByMode)
  const dragRef = useRef<DragState | null>(null)
  const canvasRef = useRef<HTMLCanvasElement | null>(null)
  const [hoverCanvasPt, setHoverCanvasPt] = useState<[number, number] | null>(null)

  const scale = getEffectiveScale(coordParams)
  const canvasW = Math.max(1, Math.round(playerSize.width + PUPPET_OVERLAY_PADDING * 2))
  const canvasH = Math.max(1, Math.round(playerSize.height + PUPPET_OVERLAY_PADDING * 2))

  useEffect(() => {
    if (!isActive) return
    const canvas = canvasRef.current
    if (!canvas) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    ctx.clearRect(0, 0, canvasW, canvasH)

    if (toolMode === 'puppet') {
      if (meshSettings.showMesh && meshPreview) {
        drawMeshWireframe(ctx, meshPreview, scale)
      }
      for (const pin of pins) {
        drawPuppetPin(ctx, pin, pin.id === selectedPinId, scale)
      }
    } else if (toolMode === 'bezier-warp') {
      drawBezierHandles(ctx, bezierWarp, coordParams.projectSize, scale)
    } else if (toolMode === 'liquify' && hoverCanvasPt) {
      const rPx = liquifySettings.radius * coordParams.projectSize.height * scale
      const innerPx = rPx * (1 - liquifySettings.feather)
      ctx.save()
      ctx.beginPath()
      ctx.arc(hoverCanvasPt[0], hoverCanvasPt[1], Math.max(4, rPx), 0, Math.PI * 2)
      ctx.strokeStyle = '#38bdf8'
      ctx.lineWidth = 1.5
      ctx.stroke()
      if (innerPx > 2) {
        ctx.beginPath()
        ctx.arc(hoverCanvasPt[0], hoverCanvasPt[1], innerPx, 0, Math.PI * 2)
        ctx.strokeStyle = 'rgba(56, 189, 248, 0.5)'
        ctx.setLineDash([4, 3])
        ctx.stroke()
        ctx.setLineDash([])
      }
      ctx.restore()
    }
  }, [
    isActive,
    toolMode,
    pins,
    selectedPinId,
    meshSettings.showMesh,
    meshPreview,
    bezierWarp,
    liquifySettings.radius,
    liquifySettings.feather,
    hoverCanvasPt,
    coordParams.projectSize,
    scale,
    canvasW,
    canvasH,
  ])

  const cancel = useCallback(() => {
    const drag = dragRef.current
    if (!drag) return
    dragRef.current = null
    releasePointer(drag)
    usePuppetWarpStore.getState().cancelDraft()
  }, [])

  useEditedTargetChange(cancel)
  useEffect(() => {
    if (!isActive) return
    function key(e: KeyboardEvent) {
      if (e.key !== 'Escape' || !dragRef.current) return
      e.preventDefault()
      e.stopPropagation()
      cancel()
    }
    const unsubscribe = onPropertyDragCancelled(() => {
      if (!dragRef.current) usePuppetWarpStore.getState().cancelDraft()
    })
    window.addEventListener('keydown', key, true)
    window.addEventListener('blur', cancel)
    return () => {
      unsubscribe()
      window.removeEventListener('keydown', key, true)
      window.removeEventListener('blur', cancel)
      cancel()
    }
  }, [cancel, isActive, toolMode, effectIds])

  function handlePointerDown(e: PointerEvent<HTMLCanvasElement>) {
    if (!isActive || e.button !== 0 || !e.isPrimary || dragRef.current) return
    const store = usePuppetWarpStore.getState()
    const start = pointerPoint(e)
    const proj = canvasToProject(start, scale)
    const base = { pointerId: e.pointerId, start, canvas: e.currentTarget }
    if (toolMode === 'puppet') {
      const hitId = hitTestPuppetPin(...start, pins, scale)
      const hit = pins.find(pin => pin.id === hitId)
      const pin = hit ?? store.addPin(proj, undefined, { live: true })
      const origin = pin.kind === 'position' ? pin.targetPos : pin.restPos
      if (hit) store.selectPin(hit.id)
      dragRef.current = { ...base, kind: 'pin', pinId: pin.id, origin, created: !hit }
    } else if (toolMode === 'bezier-warp') {
      const handle = hitTestBezierHandle(...start, bezierWarp, coordParams.projectSize, scale)
      if (!handle) return
      dragRef.current = { ...base, kind: 'bezier', handle, origin: bezierWarp[handle] }
    } else if (toolMode === 'liquify') {
      const uv = projectToNormalized(proj, coordParams.projectSize)
      dragRef.current = { ...base, kind: 'liquify', points: [uv] }
    } else return
    e.preventDefault()
    e.stopPropagation()
    e.currentTarget.setPointerCapture(e.pointerId)
  }

  function move(e: PointerEvent<HTMLCanvasElement>, finish: boolean) {
    const point = pointerPoint(e)
    if (toolMode === 'liquify') setHoverCanvasPt(point)
    const drag = dragRef.current
    if (!drag || drag.pointerId !== e.pointerId) return
    e.preventDefault()
    e.stopPropagation()
    const store = usePuppetWarpStore.getState()
    if (store.effectIdsByMode !== effectIds || store.toolMode !== toolMode) return cancel()
    if (finish) {
      dragRef.current = null
      releasePointer(drag)
    }
    if (drag.kind === 'liquify') {
      if (finish) {
        store.addLiquifyStroke(drag.points)
        onLiquifyStrokeCommit?.(drag.points)
      } else {
        drag.points.push(projectToNormalized(canvasToProject(point, scale), coordParams.projectSize))
      }
      return
    }
    // Preserve the grab offset, even when the pointer started on a handle's edge.
    const delta = canvasToProject([point[0] - drag.start[0], point[1] - drag.start[1]], scale, 0)
    if (!delta[0] && !delta[1] && !(drag.kind === 'pin' && drag.created)) {
      store.cancelDraft()
      return
    }
    const [dx, dy] = drag.kind === 'pin' ? delta : projectToNormalized(delta, coordParams.projectSize)
    const next: Point = [drag.origin[0] + dx, drag.origin[1] + dy]
    if (drag.kind === 'pin') {
      store.movePin(drag.pinId, next, { live: !finish })
      if (finish) onPinCommit?.(usePuppetWarpStore.getState().pins)
    } else {
      store.setBezierHandle(drag.handle, next, { live: !finish })
      if (finish) onBezierCommit?.(usePuppetWarpStore.getState().bezierWarp)
    }
  }

  function interrupt(e: PointerEvent<HTMLCanvasElement>) {
    if (dragRef.current?.pointerId === e.pointerId) cancel()
  }

  if (!isActive) return null

  return (
    <canvas
      ref={canvasRef}
      data-testid="puppet-warp-overlay"
      data-marquee-ignore
      className="z-50 touch-none"
      width={canvasW}
      height={canvasH}
      style={{
        position: 'absolute',
        pointerEvents: toolMode === 'mesh-warp' ? 'none' : 'auto',
        left: -PUPPET_OVERLAY_PADDING,
        top: -PUPPET_OVERLAY_PADDING,
        width: canvasW,
        height: canvasH,
        cursor: toolMode === 'liquify' ? 'crosshair' : 'pointer',
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={(e) => move(e, false)}
      onPointerUp={(e) => move(e, true)}
      onPointerCancel={interrupt}
      onLostPointerCapture={interrupt}
      onClick={(e) => e.stopPropagation()}
      onPointerLeave={() => setHoverCanvasPt(null)}
    />
  )
})
