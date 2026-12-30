import { useRef, useEffect, useCallback, memo } from 'react'
import {
  useCornerPinStore,
  type CornerPinHandle,
} from '../stores/corner-pin-store'
import type { TimelineItem } from '@/types/timeline'
import { updateItem } from '@/features/preview/deps/timeline-store'
import { useCornerPinGeometry } from '../hooks/use-corner-pin-geometry'
import type { CoordinateParams } from '../types/gizmo'
import { getEffectiveScale } from '../utils/coordinate-transform'
import { cornerPosition, dragCorner, type CornerDrag } from './corner-pin-coordinates'

interface CornerPinOverlayProps {
  coordParams: CoordinateParams
  item: TimelineItem
}

const HANDLE_RADIUS = 6
const HIT_RADIUS = 12
const PADDING = 20

const CORNER_KEYS: CornerPinHandle[] = ['topLeft', 'topRight', 'bottomRight', 'bottomLeft']

export const CornerPinOverlay = memo(function CornerPinOverlay({
  coordParams,
  item,
}: CornerPinOverlayProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const drag = useRef<(CornerDrag & { pointerId: number }) | null>(null)
  const draggingHandle = useCornerPinStore((s) => s.draggingHandle)
  const hoveredHandle = useCornerPinStore((s) => s.hoveredHandle)
  const preview = useCornerPinStore((s) => s.previewCornerPin)
  const setHovered = useCornerPinStore((s) => s.setHovered)
  const { playerSize, projectSize } = coordParams
  const { pin, frame, transform, target } = useCornerPinGeometry(item, projectSize)
  const scale = getEffectiveScale(coordParams)

  const cornerToCanvas = useCallback(
    (corner: CornerPinHandle): [number, number] => {
      const [x, y] = cornerPosition(corner, preview ?? pin, target, transform, projectSize)
      return [x * scale + PADDING, y * scale + PADDING]
    },
    [pin, preview, projectSize, scale, target, transform],
  )

  const draw = useCallback(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const dpr = window.devicePixelRatio || 1
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, canvas.width, canvas.height)

    const corners = CORNER_KEYS.map((key) => cornerToCanvas(key))

    ctx.beginPath()
    ctx.moveTo(corners[0]![0], corners[0]![1])
    ctx.lineTo(corners[1]![0], corners[1]![1])
    ctx.lineTo(corners[2]![0], corners[2]![1])
    ctx.lineTo(corners[3]![0], corners[3]![1])
    ctx.closePath()
    ctx.strokeStyle = '#22d3ee'
    ctx.lineWidth = 1.5
    ctx.setLineDash([4, 4])
    ctx.stroke()
    ctx.setLineDash([])

    ctx.beginPath()
    ctx.moveTo(corners[0]![0], corners[0]![1])
    ctx.lineTo(corners[2]![0], corners[2]![1])
    ctx.moveTo(corners[1]![0], corners[1]![1])
    ctx.lineTo(corners[3]![0], corners[3]![1])
    ctx.strokeStyle = 'rgba(34, 211, 238, 0.3)'
    ctx.lineWidth = 1
    ctx.stroke()

    const labels = ['TL', 'TR', 'BR', 'BL']
    for (let i = 0; i < 4; i++) {
      const [cx, cy] = corners[i]!
      const key = CORNER_KEYS[i]!
      const isActive = draggingHandle === key
      const isHov = hoveredHandle === key
      const radius = isActive || isHov ? HANDLE_RADIUS + 2 : HANDLE_RADIUS

      ctx.beginPath()
      ctx.arc(cx, cy, radius, 0, Math.PI * 2)
      ctx.fillStyle = isActive ? '#22d3ee' : isHov ? 'rgba(34, 211, 238, 0.8)' : 'white'
      ctx.fill()
      ctx.strokeStyle = '#22d3ee'
      ctx.lineWidth = 2
      ctx.stroke()

      ctx.fillStyle = isActive ? 'white' : '#22d3ee'
      ctx.font = '9px monospace'
      ctx.textAlign = 'center'
      ctx.fillText(labels[i]!, cx, cy - radius - 4)
    }
  }, [cornerToCanvas, draggingHandle, hoveredHandle])

  const hitTestXY = useCallback(
    (px: number, py: number): CornerPinHandle | null => {
      for (const key of CORNER_KEYS) {
        const [cx, cy] = cornerToCanvas(key)
        const dx = px - cx
        const dy = py - cy
        if (dx * dx + dy * dy <= HIT_RADIUS * HIT_RADIUS) {
          return key
        }
      }
      return null
    },
    [cornerToCanvas],
  )

  const cancel = useCallback(() => {
    const active = drag.current
    if (!active) return
    drag.current = null
    const canvas = canvasRef.current
    if (canvas?.hasPointerCapture(active.pointerId)) canvas.releasePointerCapture(active.pointerId)
    const state = useCornerPinStore.getState()
    if (state.editingItemId === item.id) state.clearPreview()
  }, [item.id])

  useEffect(() => {
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      // An active drag owns Escape before the editor's document shortcuts.
      // Let a field scrub or text edit handle its own cancellation.
      if (!drag.current && (
        event.defaultPrevented || useCornerPinStore.getState().previewCornerPin ||
        (event.target instanceof HTMLElement && event.target.matches('input, textarea, [contenteditable=true]'))
      )) return
      event.preventDefault()
      event.stopPropagation()
      cancel()
      useCornerPinStore.getState().stopEditing()
    }
    window.addEventListener('keydown', escape, true)
    window.addEventListener('blur', cancel)
    return () => {
      window.removeEventListener('keydown', escape, true)
      window.removeEventListener('blur', cancel)
      cancel()
    }
  }, [cancel, frame])

  const interrupt = (event: React.PointerEvent) => {
    if (event.pointerId === drag.current?.pointerId) cancel()
  }

  const handlePointerDown = (event: React.PointerEvent<HTMLCanvasElement>) => {
    if (drag.current || !event.isPrimary || event.button !== 0 || scale <= 0) return
    const rect = event.currentTarget.getBoundingClientRect()
    const handle = hitTestXY(event.clientX - rect.left, event.clientY - rect.top)
    if (!handle) return

    event.stopPropagation()
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
    drag.current = {
      pointerId: event.pointerId, handle, startX: event.clientX, startY: event.clientY,
      pin, transform, scale,
    }
    useCornerPinStore.getState().setDragging(handle)
  }

  const handlePointerMove = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const active = drag.current
    if (active) {
      if (active.pointerId !== event.pointerId) return
      useCornerPinStore.getState().setPreview(item.id, dragCorner(active, event.clientX, event.clientY))
      return
    }
    const rect = event.currentTarget.getBoundingClientRect()
    const hit = hitTestXY(event.clientX - rect.left, event.clientY - rect.top)
    setHovered(hit)
    event.currentTarget.style.cursor = hit ? 'move' : 'default'
  }

  const handlePointerUp = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const active = drag.current
    if (!active || active.pointerId !== event.pointerId) return
    event.stopPropagation()
    event.preventDefault()
    drag.current = null
    const state = useCornerPinStore.getState()
    if (state.editingItemId !== item.id || state.draggingHandle !== active.handle) return
    const final = dragCorner(active, event.clientX, event.clientY)
    if (final !== active.pin) updateItem(item.id, { cornerPin: final })
    state.clearPreview()
  }

  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const dpr = window.devicePixelRatio || 1
    const w = (playerSize.width + PADDING * 2) * dpr
    const h = (playerSize.height + PADDING * 2) * dpr
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w
      canvas.height = h
    }
    draw()
  }, [playerSize, draw])

  return (
    <canvas
      ref={canvasRef}
      data-testid="corner-pin-overlay"
      className="absolute z-20"
      style={{
        top: -PADDING,
        left: -PADDING,
        width: playerSize.width + PADDING * 2,
        height: playerSize.height + PADDING * 2,
        pointerEvents: 'auto',
        touchAction: 'none',
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={interrupt}
      onLostPointerCapture={interrupt}
      onPointerLeave={() => setHovered(null)}
      onClick={(e) => e.stopPropagation()}
    />
  )
})
