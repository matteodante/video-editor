import type { Rect } from '@/shared/utils/media-crop'
import type { CornerPinHandle, CornerPinValues } from '../stores/corner-pin-store'
import type { CoordinateParams, Transform } from '../types/gizmo'
import { rotatePoint } from '../utils/coordinate-transform'
import { normToCanvasPoint } from './mask-editor-pointer-drag'

export function cornerPosition(
  handle: CornerPinHandle,
  pin: CornerPinValues,
  target: Rect,
  transform: Transform,
  project: CoordinateParams['projectSize'],
): [number, number] {
  const right = handle === 'topRight' || handle === 'bottomRight'
  const bottom = handle === 'bottomRight' || handle === 'bottomLeft'
  const x = target.x + (right ? target.width : 0) + pin[handle][0]
  const y = target.y + (bottom ? target.height : 0) + pin[handle][1]
  return normToCanvasPoint(
    [x / Math.max(transform.width, 1e-6), y / Math.max(transform.height, 1e-6)],
    transform, project,
  )
}

export interface CornerDrag {
  handle: CornerPinHandle
  pin: CornerPinValues
  startX: number
  startY: number
  transform: Transform
  scale: number
}

export function dragCorner(
  { handle, pin, startX, startY, transform, scale }: CornerDrag,
  clientX: number,
  clientY: number,
): CornerPinValues {
  // Undo the rendered turn in reverse order. Deltas preserve the grab point
  // anywhere in the handle, even when the stored offsets are fractional.
  const delta = rotatePoint(
    { x: (clientX - startX) / scale, y: (clientY - startY) / scale },
    { x: 0, y: 0 }, -transform.rotation,
  )
  const dx = Math.round(delta.x * 10) / 10
  const dy = Math.round(delta.y * 10) / 10
  if (dx === 0 && dy === 0) return pin
  return {
    ...pin,
    [handle]: [
      pin[handle][0] + (transform.flipHorizontal ? -dx : dx),
      pin[handle][1] + (transform.flipVertical ? -dy : dy),
    ],
  }
}
