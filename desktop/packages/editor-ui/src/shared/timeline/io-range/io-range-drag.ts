import type { PointerEvent as ReactPointerEvent } from 'react'
import {
  useIoRangeReadoutStore,
  type IoDragReadout,
} from './io-range-readout-store'

export function beginIoPointerDrag(
  e: ReactPointerEvent,
  onMove: (clientX: number) => string | IoDragReadout | void,
  onEnd?: () => void,
): (() => void) | null {
  if (e.button !== 0) return null
  e.preventDefault()
  e.stopPropagation()

  const target = e.currentTarget
  const { pointerId } = e
  try {
    target.setPointerCapture(pointerId)
  } catch {
  }

  const publish = (clientX: number, clientY: number) => {
    const update = onMove(clientX)
    useIoRangeReadoutStore.getState().setReadout(
      typeof update === 'string'
        ? { label: update, x: clientX, y: clientY }
        : (update ?? null),
    )
  }

  function move(ev: PointerEvent) {
    if (ev.pointerId === pointerId) publish(ev.clientX, ev.clientY)
  }
  function end(ev: PointerEvent) {
    if (ev.pointerId === pointerId) cleanup()
  }
  function cleanup() {
    document.removeEventListener('pointermove', move)
    document.removeEventListener('pointerup', end)
    document.removeEventListener('pointercancel', end)
    try {
      target.releasePointerCapture(pointerId)
    } catch {
      // Already released (the normal case on pointerup) — ignore.
    }
    useIoRangeReadoutStore.getState().setReadout(null)
    onEnd?.()
  }

  document.addEventListener('pointermove', move)
  document.addEventListener('pointerup', end)
  document.addEventListener('pointercancel', end)
  publish(e.clientX, e.clientY)
  return cleanup
}
