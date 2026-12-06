import type { GizmoState, GizmoHandle, Transform, Point } from '../types/gizmo'
import type { TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { rotatePoint, getAngleFromCenter, getTransformAnchor } from './coordinate-transform'

const MIN_SIZE = 20

function hasAnimatedAnchorAxis(
  item: TimelineItem,
  itemKeyframes: ItemKeyframes | undefined,
  axis: 'anchorX' | 'anchorY',
): boolean {
  if (
    itemKeyframes?.properties.some(
      (property) => property.property === axis && property.keyframes.length > 0,
    ) ||
    itemKeyframes?.vectorProperties?.some(
      (property) => property.property === 'anchor' && property.keyframes.length > 0,
    )
  ) {
    return true
  }

  const controlsAxis = (property: string): boolean => property === axis || property === 'anchor'
  if (
    itemKeyframes?.propertyLinks?.some(
      (link) => link.enabled && controlsAxis(link.targetProperty),
    ) ||
    itemKeyframes?.expressions?.some(
      (expression) => expression.enabled && controlsAxis(expression.targetProperty),
    )
  ) {
    return true
  }

  return (
    item.motionLayers?.some(
      (layer) =>
        layer.enabled &&
        layer.tracks.some((track) => track.property === axis && track.keyframes.length > 0),
    ) ?? false
  )
}

export function prepareScaleStartTransform(
  currentTransform: Transform,
  item: TimelineItem,
  itemKeyframes: ItemKeyframes | undefined,
  propertiesPreview: Partial<Transform> | undefined,
): Transform {
  const result = { ...currentTransform }

  for (const axis of ['anchorX', 'anchorY'] as const) {
    const isExplicit =
      item.transform?.[axis] !== undefined ||
      propertiesPreview?.[axis] !== undefined ||
      hasAnimatedAnchorAxis(item, itemKeyframes, axis)
    if (!isExplicit) result[axis] = undefined
  }

  return result
}

export function calculateTransform(
  gizmo: GizmoState,
  currentPoint: Point,
  shiftKey: boolean,
  canvasWidth: number,
  canvasHeight: number,
  cornerAnchored: boolean = false,
): Transform {
  switch (gizmo.mode) {
    case 'translate':
      return calculateTranslation(gizmo.startTransform, gizmo.startPoint, currentPoint)
    case 'scale':
      return calculateScale(
        gizmo.startTransform,
        gizmo.activeHandle!,
        gizmo.startPoint,
        currentPoint,
        !shiftKey,
        canvasWidth,
        canvasHeight,
        cornerAnchored,
      )
    case 'rotate':
      return calculateRotation(
        gizmo.startTransform,
        gizmo.startPoint,
        currentPoint,
        canvasWidth,
        canvasHeight,
      )
    default:
      return gizmo.startTransform
  }
}

function calculateTranslation(start: Transform, startPoint: Point, currentPoint: Point): Transform {
  return {
    ...start,
    x: start.x + (currentPoint.x - startPoint.x),
    y: start.y + (currentPoint.y - startPoint.y),
  }
}

function calculateScale(
  start: Transform,
  handle: GizmoHandle,
  startPoint: Point,
  currentPoint: Point,
  maintainAspectRatio: boolean,
  canvasWidth: number,
  canvasHeight: number,
  cornerAnchored: boolean = false,
): Transform {
  const centerX = canvasWidth / 2 + start.x
  const centerY = canvasHeight / 2 + start.y
  const anchor = getTransformAnchor(start, canvasWidth, canvasHeight)

  const localStart = rotatePoint(startPoint, anchor, -start.rotation)
  const localCurrent = rotatePoint(currentPoint, anchor, -start.rotation)

  const affectsLeft = handle.includes('w')
  const affectsRight = handle.includes('e')
  const affectsTop = handle.includes('n')
  const affectsBottom = handle.includes('s')
  const isCornerHandle = (affectsLeft || affectsRight) && (affectsTop || affectsBottom)

  let newWidth: number
  let newHeight: number

  if (maintainAspectRatio && isCornerHandle) {
    if (cornerAnchored) {
      const pinnedX = affectsRight ? centerX - start.width / 2 : centerX + start.width / 2
      const pinnedY = affectsBottom ? centerY - start.height / 2 : centerY + start.height / 2

      const startDist = Math.hypot(localStart.x - pinnedX, localStart.y - pinnedY)
      const currentDist = Math.hypot(localCurrent.x - pinnedX, localCurrent.y - pinnedY)

      const scaleFactor = startDist > 0 ? currentDist / startDist : 1
      newWidth = Math.max(MIN_SIZE, start.width * scaleFactor)
      newHeight = Math.max(MIN_SIZE, start.height * scaleFactor)
    } else {
      const startDist = Math.hypot(localStart.x - anchor.x, localStart.y - anchor.y)
      const currentDist = Math.hypot(localCurrent.x - anchor.x, localCurrent.y - anchor.y)

      const scaleFactor = startDist > 0 ? currentDist / startDist : 1
      newWidth = Math.max(MIN_SIZE, start.width * scaleFactor)
      newHeight = Math.max(MIN_SIZE, start.height * scaleFactor)
    }
  } else {
    const dx = localCurrent.x - localStart.x
    const dy = localCurrent.y - localStart.y

    const multiplier = cornerAnchored ? 1 : 2
    let widthDelta = 0
    let heightDelta = 0

    if (affectsRight) {
      widthDelta = dx * multiplier
    } else if (affectsLeft) {
      widthDelta = -dx * multiplier
    }

    if (affectsBottom) {
      heightDelta = dy * multiplier
    } else if (affectsTop) {
      heightDelta = -dy * multiplier
    }

    newWidth = Math.max(MIN_SIZE, start.width + widthDelta)
    newHeight = Math.max(MIN_SIZE, start.height + heightDelta)

    if (maintainAspectRatio) {
      const aspectRatio = start.width / start.height
      const isHorizontalEdge = (affectsLeft || affectsRight) && !(affectsTop || affectsBottom)

      if (isHorizontalEdge) {
        newHeight = newWidth / aspectRatio
      } else {
        newWidth = newHeight * aspectRatio
      }
    }
  }

  const startAnchorX = start.anchorX ?? start.width / 2
  const startAnchorY = start.anchorY ?? start.height / 2
  const nextAnchorX = start.anchorX ?? newWidth / 2
  const nextAnchorY = start.anchorY ?? newHeight / 2

  const rad = (start.rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)

  let localShiftX = 0
  let localShiftY = 0
  if (cornerAnchored) {
    if (affectsRight) {
      localShiftX = (0 - startAnchorX) - (0 - nextAnchorX)
    } else if (affectsLeft) {
      localShiftX = (start.width - startAnchorX) - (newWidth - nextAnchorX)
    }

    if (affectsBottom) {
      localShiftY = (0 - startAnchorY) - (0 - nextAnchorY)
    } else if (affectsTop) {
      localShiftY = (start.height - startAnchorY) - (newHeight - nextAnchorY)
    }
  }

  const newX =
    start.x +
    (newWidth / 2 - nextAnchorX) -
    (start.width / 2 - startAnchorX) +
    localShiftX * cos -
    localShiftY * sin
  const newY =
    start.y +
    (newHeight / 2 - nextAnchorY) -
    (start.height / 2 - startAnchorY) +
    localShiftX * sin +
    localShiftY * cos

  return {
    ...start,
    x: newX,
    y: newY,
    width: newWidth,
    height: newHeight,
  }
}

function calculateRotation(
  start: Transform,
  startPoint: Point,
  currentPoint: Point,
  canvasWidth: number,
  canvasHeight: number,
): Transform {
  const center = getTransformAnchor(start, canvasWidth, canvasHeight)

  const startAngle = getAngleFromCenter(startPoint, center)
  const currentAngle = getAngleFromCenter(currentPoint, center)
  const deltaAngle = currentAngle - startAngle

  let newRotation = start.rotation + deltaAngle
  while (newRotation > 180) newRotation -= 360
  while (newRotation < -180) newRotation += 360

  return {
    ...start,
    rotation: newRotation,
  }
}
