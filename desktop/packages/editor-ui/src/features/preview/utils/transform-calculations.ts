import type { GizmoState, GizmoHandle, Transform, Point } from '../types/gizmo'
import type { TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { isAutoKeyframeEnabled } from '@/features/preview/deps/keyframes-contract'
import { calculateAnchorDrag } from './anchor-gizmo'
import { hasAnimatedTransformAxis } from '@/shared/utils/transform-anchor'
import { rotatePoint, getAngleFromCenter, getTransformAnchor, getTransformCenter, getDisplayAnchor, unwrapRotation } from './coordinate-transform'

const MIN_SIZE = 20

export function prepareScaleStartTransform(
  currentTransform: Transform,
  item: TimelineItem,
  itemKeyframes: ItemKeyframes | undefined,
  propertiesPreview: Partial<Transform> | undefined,
): Transform {
  const result = { ...currentTransform }

  for (const axis of ['anchorX', 'anchorY'] as const) {
    if (hasAnimatedTransformAxis(itemKeyframes, axis) || propertiesPreview?.[axis] !== undefined) continue
    if (item.transform?.[axis] === undefined) {
      result[axis] = undefined
      continue
    }
    const dimension = axis === 'anchorX' ? 'width' : 'height'
    if (hasAnimatedTransformAxis(itemKeyframes, dimension) || isAutoKeyframeEnabled(item.id, dimension)) {
      result[axis === 'anchorX' ? 'scaleAnchorX' : 'scaleAnchorY'] = true
    }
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
  previousRotation = gizmo.startTransform.rotation,
): Transform {
  switch (gizmo.mode) {
    case 'anchor':
      return calculateAnchorDrag(gizmo.startTransform, gizmo.startPoint, currentPoint)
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
        previousRotation,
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
  const { x: centerX, y: centerY } = getTransformCenter(start, canvasWidth, canvasHeight)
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

  return resizeAroundPivot(start, handle, newWidth, newHeight, cornerAnchored)
}

export function resizeAroundPivot(
  start: Transform,
  handle: GizmoHandle,
  newWidth: number,
  newHeight: number,
  cornerAnchored: boolean,
): Transform {
  const startAnchorX = start.anchorX ?? start.width / 2
  const startAnchorY = start.anchorY ?? start.height / 2
  const nextAnchorX = start.scaleAnchorX && start.width > 0
    ? startAnchorX * (newWidth / start.width) : start.anchorX ?? newWidth / 2
  const nextAnchorY = start.scaleAnchorY && start.height > 0
    ? startAnchorY * (newHeight / start.height) : start.anchorY ?? newHeight / 2

  const rad = (start.rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)

  let localShiftX = 0
  let localShiftY = 0
  if (cornerAnchored) {
    const from = getDisplayAnchor(start)
    const to = getDisplayAnchor({
      ...start, width: newWidth, height: newHeight, anchorX: nextAnchorX, anchorY: nextAnchorY,
    })
    if (handle.includes('e')) {
      localShiftX = to.x - from.x
    } else if (handle.includes('w')) {
      localShiftX = (start.width - from.x) - (newWidth - to.x)
    }

    if (handle.includes('s')) {
      localShiftY = to.y - from.y
    } else if (handle.includes('n')) {
      localShiftY = (start.height - from.y) - (newHeight - to.y)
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
    ...(start.scaleAnchorX && { anchorX: nextAnchorX }),
    ...(start.scaleAnchorY && { anchorY: nextAnchorY }),
  }
}

function calculateRotation(
  start: Transform,
  startPoint: Point,
  currentPoint: Point,
  canvasWidth: number,
  canvasHeight: number,
  previousRotation: number,
): Transform {
  const center = getTransformAnchor(start, canvasWidth, canvasHeight)

  const startAngle = getAngleFromCenter(startPoint, center)
  const currentAngle = getAngleFromCenter(currentPoint, center)
  const deltaAngle = currentAngle - startAngle

  return {
    ...start,
    rotation: unwrapRotation(start.rotation + deltaAngle, previousRotation),
  }
}
