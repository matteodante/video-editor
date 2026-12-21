import type { Point, Transform } from '../types/gizmo'

function rotateVector(point: Point, angleDegrees: number): Point {
  const radians = (angleDegrees * Math.PI) / 180
  const cos = Math.cos(radians)
  const sin = Math.sin(radians)
  return {
    x: point.x * cos - point.y * sin,
    y: point.x * sin + point.y * cos,
  }
}

export function calculateAnchorDrag(
  startTransform: Transform,
  startPoint: Point,
  currentPoint: Point,
): Transform {
  const worldDelta = {
    x: currentPoint.x - startPoint.x,
    y: currentPoint.y - startPoint.y,
  }
  const localDelta = rotateVector(worldDelta, -startTransform.rotation)
  if (startTransform.flipHorizontal) localDelta.x *= -1
  if (startTransform.flipVertical) localDelta.y *= -1
  return {
    ...startTransform,
    x: startTransform.x + worldDelta.x - localDelta.x,
    y: startTransform.y + worldDelta.y - localDelta.y,
    anchorX: (startTransform.anchorX ?? startTransform.width / 2) + localDelta.x,
    anchorY: (startTransform.anchorY ?? startTransform.height / 2) + localDelta.y,
  }
}
