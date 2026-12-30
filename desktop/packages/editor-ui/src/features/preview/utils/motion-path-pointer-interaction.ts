export interface MotionPathPointerInteractionOptions {
  target: Element
  pointerId: number
  onMove: (event: PointerEvent) => void
  onCommit: (event: PointerEvent) => void
  onCancel: () => void
}

export function attachWindowMotionPathPointerInteraction({
  target,
  pointerId,
  onMove,
  onCommit,
  onCancel,
}: MotionPathPointerInteractionOptions): () => void {
  const capture = { capture: true }
  const cleanup = () => {
    window.removeEventListener('pointermove', handlePointerMove)
    window.removeEventListener('pointerup', handlePointerUp)
    window.removeEventListener('pointercancel', handlePointerCancel, capture)
    window.removeEventListener('lostpointercapture', handlePointerCancel, capture)
    window.removeEventListener('keydown', handleKeyDown, capture)
    window.removeEventListener('blur', cancel)
    if (target.hasPointerCapture(pointerId)) target.releasePointerCapture(pointerId)
  }

  const handlePointerMove = (event: PointerEvent) => {
    if (event.pointerId === pointerId) onMove(event)
  }

  const handlePointerUp = (event: PointerEvent) => {
    if (event.pointerId !== pointerId) return
    cleanup()
    onCommit(event)
  }

  const cancel = () => {
    cleanup()
    onCancel()
  }

  const handlePointerCancel = (event: PointerEvent) => {
    if (event.pointerId === pointerId) cancel()
  }

  const handleKeyDown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape') return
    event.preventDefault()
    event.stopImmediatePropagation()
    cancel()
  }

  target.setPointerCapture(pointerId)
  window.addEventListener('pointermove', handlePointerMove)
  window.addEventListener('pointerup', handlePointerUp)
  window.addEventListener('pointercancel', handlePointerCancel, capture)
  window.addEventListener('lostpointercapture', handlePointerCancel, capture)
  window.addEventListener('keydown', handleKeyDown, capture)
  window.addEventListener('blur', cancel)

  return cleanup
}
