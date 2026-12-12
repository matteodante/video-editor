import { useCallback, useEffect, useRef, useState } from 'react'
import type { SpeedCurve } from '@/studio/speed'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { setSpeedCurve } from '../actions'
import { clampCurveSpeed, curveOnItem, roundCurveSpeed, withKeyFrame, withKeySpeed } from './curve-on-item'
import { plotYToSpeed } from './graph-geometry'

export interface SpeedKeyDragStart {
  index: number
  clientX: number
  clientY: number
  plotTop: number
  plotHeight: number
}

interface KeyDragState extends SpeedKeyDragStart {
  frame: number
  speed: number
  duration: number
  baseCurve: SpeedCurve
  latestCurve: SpeedCurve | null
}

function curvesEqual(left: SpeedCurve, right: SpeedCurve): boolean {
  if (left.keys.length !== right.keys.length) return false
  return left.keys.every((key, index) => {
    const other = right.keys[index]!
    return key.frame === other.frame && key.speed === other.speed
  })
}

function draggedFrame(drag: KeyDragState, clientX: number, currentDuration: number, pixelsPerFrame: number): number {
  const deltaFrames = (clientX - drag.clientX) / pixelsPerFrame
  const shapePosition = (drag.frame + deltaFrames) / drag.duration
  return Math.round(shapePosition * Math.max(1, currentDuration))
}

export function useSpeedCurveKeyDrag({
  itemId,
  fps,
  pixelsPerSecond,
}: {
  itemId: string
  fps: number
  pixelsPerSecond: number
}): {
  draggingIndex: number | null
  previewCurve: SpeedCurve | null
  beginDrag: (start: SpeedKeyDragStart) => void
} {
  const [draggingIndex, setDraggingIndex] = useState<number | null>(null)
  const [previewCurve, setPreviewCurve] = useState<SpeedCurve | null>(null)
  const dragRef = useRef<KeyDragState | null>(null)

  const beginDrag = useCallback(
    (start: SpeedKeyDragStart) => {
      const item = useItemsStore.getState().itemById[itemId]
      if (!item) return
      const curve = curveOnItem(item)
      const key = curve.keys[start.index]
      if (!key) return
      dragRef.current = {
        ...start,
        frame: key.frame,
        speed: key.speed,
        duration: Math.max(1, Math.round(item.durationInFrames)),
        baseCurve: curve,
        latestCurve: null,
      }
      setDraggingIndex(start.index)
    },
    [itemId],
  )

  useEffect(() => {
    if (draggingIndex === null) return

    const commit = () => {
      const drag = dragRef.current
      if (!drag) return
      dragRef.current = null
      setDraggingIndex(null)
      setPreviewCurve(null)
      if (drag.latestCurve && !curvesEqual(drag.latestCurve, drag.baseCurve)) {
        void setSpeedCurve(itemId, drag.latestCurve)
      }
    }

    const cancel = () => {
      dragRef.current = null
      setDraggingIndex(null)
      setPreviewCurve(null)
    }

    const handleMove = (event: PointerEvent) => {
      const drag = dragRef.current
      if (!drag) return
      const base = drag.baseCurve
      const last = base.keys.length - 1
      if (drag.index < 0 || drag.index > last) return

      const speed = roundCurveSpeed(clampCurveSpeed(plotYToSpeed(event.clientY - drag.plotTop, drag.plotHeight)))
      let next = withKeySpeed(base, drag.index, speed)
      if (drag.index > 0 && drag.index < last) {
        const pixelsPerFrame = pixelsPerSecond / Math.max(1, fps)
        next = withKeyFrame(
          next,
          drag.index,
          draggedFrame(drag, event.clientX, drag.duration, pixelsPerFrame),
        )
      }
      if (drag.latestCurve && curvesEqual(next, drag.latestCurve)) return
      drag.latestCurve = next
      setPreviewCurve(next)
    }

    window.addEventListener('pointermove', handleMove)
    window.addEventListener('pointerup', commit)
    window.addEventListener('pointercancel', cancel)
    return () => {
      window.removeEventListener('pointermove', handleMove)
      window.removeEventListener('pointerup', commit)
      window.removeEventListener('pointercancel', cancel)
      cancel()
    }
  }, [draggingIndex, fps, itemId, pixelsPerSecond])

  return { draggingIndex, previewCurve, beginDrag }
}
