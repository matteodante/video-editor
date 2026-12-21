import type { Transform, Point, BoundingBox, GroupTransformState } from '../types/gizmo'
import { getTransformAnchor, rotatePoint, getTransformCenter, unwrapRotation } from './coordinate-transform'

const MIN_SIZE = 20

function visibleCenter(transform: Transform, width: number, height: number) {
  const centre = getTransformCenter(transform, width, height)
  return rotatePoint(centre, getTransformAnchor(transform, width, height), transform.rotation)
}

export function calculateGroupBounds(
  transforms: Map<string, Transform>,
  canvasWidth: number,
  canvasHeight: number,
): BoundingBox {
  let minX = Infinity
  let minY = Infinity
  let maxX = -Infinity
  let maxY = -Infinity

  for (const transform of transforms.values()) {
    const center = getTransformCenter(transform, canvasWidth, canvasHeight)
    const halfWidth = transform.width / 2
    const halfHeight = transform.height / 2

    if (transform.rotation === 0) {
      minX = Math.min(minX, center.x - halfWidth)
      minY = Math.min(minY, center.y - halfHeight)
      maxX = Math.max(maxX, center.x + halfWidth)
      maxY = Math.max(maxY, center.y + halfHeight)
      continue
    }

    const corners = [
      { x: center.x - halfWidth, y: center.y - halfHeight },
      { x: center.x + halfWidth, y: center.y - halfHeight },
      { x: center.x + halfWidth, y: center.y + halfHeight },
      { x: center.x - halfWidth, y: center.y + halfHeight },
    ]

    const anchor = getTransformAnchor(transform, canvasWidth, canvasHeight)
    for (const corner of corners) {
      const rotated = rotatePoint(corner, anchor, transform.rotation)
      minX = Math.min(minX, rotated.x)
      minY = Math.min(minY, rotated.y)
      maxX = Math.max(maxX, rotated.x)
      maxY = Math.max(maxY, rotated.y)
    }
  }

  return {
    left: minX,
    top: minY,
    right: maxX,
    bottom: maxY,
    width: maxX - minX,
    height: maxY - minY,
  }
}

export function initializeGroupState(
  itemIds: string[],
  transforms: Map<string, Transform>,
  canvasWidth: number,
  canvasHeight: number,
): GroupTransformState {
  const groupBounds = calculateGroupBounds(transforms, canvasWidth, canvasHeight)
  const groupCenter: Point = {
    x: (groupBounds.left + groupBounds.right) / 2,
    y: (groupBounds.top + groupBounds.bottom) / 2,
  }

  const itemOffsets = new Map<string, Point>()

  for (const [id, transform] of transforms) {
    const itemCenter = visibleCenter(transform, canvasWidth, canvasHeight)

    itemOffsets.set(id, {
      x: itemCenter.x - groupCenter.x,
      y: itemCenter.y - groupCenter.y,
    })
  }

  return {
    itemIds,
    groupBounds,
    groupCenter,
    itemTransforms: new Map(transforms),
    itemOffsets,
  }
}

export function applyGroupTranslation(
  groupState: GroupTransformState,
  deltaX: number,
  deltaY: number,
): Map<string, Transform> {
  const result = new Map<string, Transform>()

  for (const [id, startTransform] of groupState.itemTransforms) {
    result.set(id, {
      ...startTransform,
      x: startTransform.x + deltaX,
      y: startTransform.y + deltaY,
    })
  }

  return result
}

export function applyGroupScale(
  groupState: GroupTransformState,
  scaleFactorX: number,
  scaleFactorY: number,
  canvasWidth: number,
  canvasHeight: number,
  maintainAspectRatio: boolean = true,
): Map<string, Transform> {
  const result = new Map<string, Transform>()
  const { groupCenter, itemOffsets, itemTransforms } = groupState

  const scaleFactor = maintainAspectRatio ? Math.max(scaleFactorX, scaleFactorY) : 1
  const finalScaleX = maintainAspectRatio ? scaleFactor : scaleFactorX
  const finalScaleY = maintainAspectRatio ? scaleFactor : scaleFactorY

  const minScaleX = MIN_SIZE / Math.max(...Array.from(itemTransforms.values()).map((t) => t.width))
  const minScaleY = MIN_SIZE / Math.max(...Array.from(itemTransforms.values()).map((t) => t.height))
  const clampedScaleX = Math.max(minScaleX, finalScaleX)
  const clampedScaleY = Math.max(minScaleY, finalScaleY)

  for (const [id, startTransform] of itemTransforms) {
    const offset = itemOffsets.get(id)!

    const newOffsetX = offset.x * clampedScaleX
    const newOffsetY = offset.y * clampedScaleY

    const newCenterX = groupCenter.x + newOffsetX
    const newCenterY = groupCenter.y + newOffsetY

    const width = Math.max(MIN_SIZE, startTransform.width * clampedScaleX)
    const height = Math.max(MIN_SIZE, startTransform.height * clampedScaleY)
    const resized = {
      ...startTransform,
      width,
      height,
      anchorX: startTransform.scaleAnchorX && startTransform.width > 0
        ? (startTransform.anchorX ?? startTransform.width / 2) * (width / startTransform.width)
        : startTransform.anchorX ?? width / 2,
      anchorY: startTransform.scaleAnchorY && startTransform.height > 0
        ? (startTransform.anchorY ?? startTransform.height / 2) * (height / startTransform.height)
        : startTransform.anchorY ?? height / 2,
    }
    const center = visibleCenter(resized, canvasWidth, canvasHeight)
    result.set(id, {
      ...resized,
      x: startTransform.x + newCenterX - center.x,
      y: startTransform.y + newCenterY - center.y,
    })
  }

  return result
}

export function applyGroupRotation(
  groupState: GroupTransformState,
  rotationDelta: number,
  canvasWidth: number,
  canvasHeight: number,
): Map<string, Transform> {
  const result = new Map<string, Transform>()
  const { groupCenter, itemTransforms } = groupState

  for (const [id, startTransform] of itemTransforms) {
    const anchor = getTransformAnchor(startTransform, canvasWidth, canvasHeight)
    const rotatedAnchor = rotatePoint(anchor, groupCenter, rotationDelta)

    result.set(id, {
      ...startTransform,
      x: startTransform.x + rotatedAnchor.x - anchor.x,
      y: startTransform.y + rotatedAnchor.y - anchor.y,
      rotation: startTransform.rotation + rotationDelta,
    })
  }

  return result
}

export function calculateGroupScaleFactor(
  groupState: GroupTransformState,
  startPoint: Point,
  currentPoint: Point,
): number {
  const { groupCenter } = groupState

  const startDist = Math.sqrt(
    Math.pow(startPoint.x - groupCenter.x, 2) + Math.pow(startPoint.y - groupCenter.y, 2),
  )
  const currentDist = Math.sqrt(
    Math.pow(currentPoint.x - groupCenter.x, 2) + Math.pow(currentPoint.y - groupCenter.y, 2),
  )

  return startDist > 0 ? currentDist / startDist : 1
}

export function calculateGroupRotationDelta(
  groupState: GroupTransformState,
  startPoint: Point,
  currentPoint: Point,
  previousDelta = 0,
): number {
  const { groupCenter } = groupState

  const startAngle =
    Math.atan2(startPoint.y - groupCenter.y, startPoint.x - groupCenter.x) * (180 / Math.PI)

  const currentAngle =
    Math.atan2(currentPoint.y - groupCenter.y, currentPoint.x - groupCenter.x) * (180 / Math.PI)

  return unwrapRotation(currentAngle - startAngle, previousDelta)
}
