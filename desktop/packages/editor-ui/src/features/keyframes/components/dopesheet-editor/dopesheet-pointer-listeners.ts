import { useEffect, useEffectEvent, type RefObject } from 'react'

export function addWindowPointerListeners(
  handlePointerMove: (event: PointerEvent) => void,
  handlePointerUp: (event: PointerEvent) => void,
  handlePointerCancel?: (event: PointerEvent) => void,
): () => void {
  window.addEventListener('pointermove', handlePointerMove)
  window.addEventListener('pointerup', handlePointerUp)
  if (handlePointerCancel) window.addEventListener('pointercancel', handlePointerCancel)

  return () => {
    window.removeEventListener('pointermove', handlePointerMove)
    window.removeEventListener('pointerup', handlePointerUp)
    if (handlePointerCancel) window.removeEventListener('pointercancel', handlePointerCancel)
  }
}

// A drag survives re-renders of its preview. Only interrupt it on an actual
// cancellation or unmount, never when the callbacks change identity.
export function useKeyframeDragCancellation<T extends { pointerId: number; target: Element }>(
  dragRef: RefObject<T | null>,
  onCancel: (drag: T, unmounting: boolean) => void,
) {
  const cancel = useEffectEvent((unmounting = false) => {
    const drag = dragRef.current
    if (!drag) return
    dragRef.current = null
    if (drag.target.hasPointerCapture(drag.pointerId)) {
      drag.target.releasePointerCapture(drag.pointerId)
    }
    onCancel(drag, unmounting)
  })

  useEffect(() => {
    const capture = { capture: true }
    const interrupt = (event: PointerEvent) => {
      if (dragRef.current?.pointerId === event.pointerId) cancel()
    }
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || !dragRef.current) return
      event.preventDefault()
      event.stopImmediatePropagation()
      cancel()
    }
    const blur = () => cancel()
    window.addEventListener('keydown', escape, capture)
    window.addEventListener('blur', blur)
    window.addEventListener('pointercancel', interrupt, capture)
    window.addEventListener('lostpointercapture', interrupt, capture)
    return () => {
      window.removeEventListener('keydown', escape, capture)
      window.removeEventListener('blur', blur)
      window.removeEventListener('pointercancel', interrupt, capture)
      window.removeEventListener('lostpointercapture', interrupt, capture)
      cancel(true)
    }
  }, [dragRef])
}
