import type { Point, Transform } from '../types/gizmo'

export type TransformOperation = 'move' | 'resize' | 'rotate' | 'anchor'

export function suppressReleaseClick(): void {
  let timeoutId: number | null = null
  const cleanup = () => {
    window.removeEventListener('click', handleClick, true)
    if (timeoutId !== null) window.clearTimeout(timeoutId)
  }
  const handleClick = (event: MouseEvent) => {
    event.preventDefault()
    event.stopPropagation()
    event.stopImmediatePropagation()
    cleanup()
  }

  window.addEventListener('click', handleClick, true)
  timeoutId = window.setTimeout(cleanup, 0)
}

export function suppressPendingReleaseClick(): void {
  let armed = true
  const disarm = () => {
    if (!armed) return
    armed = false
    window.removeEventListener('mouseup', handleRelease, true)
    window.removeEventListener('pointerup', handleRelease, true)
    window.removeEventListener('mousedown', disarm, true)
    window.removeEventListener('pointerdown', disarm, true)
    window.removeEventListener('blur', disarm)
  }
  const handleRelease = () => {
    if (!armed) return
    disarm()
    suppressReleaseClick()
  }

  window.addEventListener('mouseup', handleRelease, true)
  window.addEventListener('pointerup', handleRelease, true)
  window.addEventListener('mousedown', disarm, true)
  window.addEventListener('pointerdown', disarm, true)
  window.addEventListener('blur', disarm)
}

function hasTransformChanged(a: Transform, b: Transform): boolean {
  const tolerance = 0.01
  return (
    Math.abs(a.x - b.x) > tolerance ||
    Math.abs(a.y - b.y) > tolerance ||
    Math.abs(a.width - b.width) > tolerance ||
    Math.abs(a.height - b.height) > tolerance ||
    Math.abs((a.anchorX ?? a.width / 2) - (b.anchorX ?? b.width / 2)) > tolerance ||
    Math.abs((a.anchorY ?? a.height / 2) - (b.anchorY ?? b.height / 2)) > tolerance ||
    Math.abs(a.rotation - b.rotation) > tolerance
  )
}

function finishWindowTransformInteraction({
  removeListeners,
  startTransform,
  endInteraction,
  onTransformEnd,
  operation,
  afterFinish,
}: {
  removeListeners: () => void
  startTransform: Transform
  endInteraction: () => Transform | null
  onTransformEnd: (transform: Transform, operation: TransformOperation, start: Transform) => void
  operation: TransformOperation
  afterFinish?: () => void
}): void {
  removeListeners()
  document.body.style.cursor = ''

  const finalTransform = endInteraction()
  if (finalTransform && hasTransformChanged(startTransform, finalTransform)) {
    onTransformEnd(finalTransform, operation, startTransform)
  }

  afterFinish?.()
}

export function attachWindowTransformInteraction({
  toCanvasPoint,
  updateInteraction,
  startTransform,
  endInteraction,
  onTransformEnd,
  operation,
  afterFinish,
}: {
  toCanvasPoint: (event: MouseEvent) => Point
  updateInteraction: (point: Point, shiftKey: boolean, ctrlKey: boolean, altKey: boolean) => void
  startTransform: Transform
  endInteraction: () => Transform | null
  onTransformEnd: (transform: Transform, operation: TransformOperation, start: Transform) => void
  operation: TransformOperation
  afterFinish?: () => void
}): (options?: { suppressNextRelease?: boolean }) => void {
  let finished = false

  const removeListeners = () => {
    window.removeEventListener('mousemove', handleMouseMove)
    window.removeEventListener('mouseup', handleMouseUp)
  }

  const handleMouseMove = (moveEvent: MouseEvent) => {
    if (finished) return
    const movePoint = toCanvasPoint(moveEvent)
    updateInteraction(movePoint, moveEvent.shiftKey, moveEvent.ctrlKey, moveEvent.altKey)
  }

  const handleMouseUp = (upEvent: MouseEvent) => {
    if (finished) return
    finished = true
    suppressReleaseClick()
    updateInteraction(
      toCanvasPoint(upEvent),
      upEvent.shiftKey,
      upEvent.ctrlKey,
      upEvent.altKey,
    )
    finishWindowTransformInteraction({
      removeListeners,
      startTransform,
      endInteraction,
      onTransformEnd,
      operation,
      afterFinish,
    })
  }

  window.addEventListener('mousemove', handleMouseMove)
  window.addEventListener('mouseup', handleMouseUp)

  return (options) => {
    if (finished) return
    finished = true
    removeListeners()
    document.body.style.cursor = ''
    if (options?.suppressNextRelease) {
      suppressPendingReleaseClick()
    }
  }
}
