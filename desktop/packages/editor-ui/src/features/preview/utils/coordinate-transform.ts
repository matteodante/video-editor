import type { Point, CoordinateParams, Transform } from '../types/gizmo'

export const HANDLE_SIZE = 8
export const ROTATION_HANDLE_OFFSET = 24

export function getEffectiveScale(params: CoordinateParams): number {
  const { playerSize, projectSize, zoom } = params

  if (zoom === -1) {
    return Math.min(playerSize.width / projectSize.width, playerSize.height / projectSize.height)
  }

  return zoom
}

export function screenToCanvas(screenX: number, screenY: number, params: CoordinateParams): Point {
  const { containerRect, playerSize } = params
  const scale = getEffectiveScale(params)

  const playerOffsetX = (containerRect.width - playerSize.width) / 2
  const playerOffsetY = (containerRect.height - playerSize.height) / 2

  const playerX = screenX - containerRect.left - playerOffsetX
  const playerY = screenY - containerRect.top - playerOffsetY

  return {
    x: playerX / scale,
    y: playerY / scale,
  }
}

export function rotatePoint(point: Point, center: Point, angleDegrees: number): Point {
  const rad = (angleDegrees * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  const dx = point.x - center.x
  const dy = point.y - center.y

  return {
    x: center.x + dx * cos - dy * sin,
    y: center.y + dx * sin + dy * cos,
  }
}

// The renderer reflects the content around its pivot. The UI keeps the handles
// in visual order, so the pivot is measured from the reflected edge of the box.
export function getDisplayAnchor(transform: Transform): Point {
  const x = transform.anchorX ?? transform.width / 2
  const y = transform.anchorY ?? transform.height / 2
  return {
    x: transform.flipHorizontal ? transform.width - x : x,
    y: transform.flipVertical ? transform.height - y : y,
  }
}

export function getTransformCenter(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
): Point {
  const anchor = getTransformAnchor(transform, canvasWidth, canvasHeight)
  const displayed = getDisplayAnchor(transform)
  return {
    x: anchor.x - displayed.x + transform.width / 2,
    y: anchor.y - displayed.y + transform.height / 2,
  }
}

export function getTransformAnchor(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
): Point {
  const left = canvasWidth / 2 + transform.x - transform.width / 2
  const top = canvasHeight / 2 + transform.y - transform.height / 2

  return {
    x: left + (transform.anchorX ?? transform.width / 2),
    y: top + (transform.anchorY ?? transform.height / 2),
  }
}

export function getScreenTransformOrigin(transform: Transform, params: CoordinateParams): string {
  const scale = getEffectiveScale(params)
  const anchor = getDisplayAnchor(transform)
  return `${anchor.x * scale}px ${anchor.y * scale}px`
}

export function transformToScreenBounds(
  transform: Transform,
  params: CoordinateParams,
): { left: number; top: number; width: number; height: number } {
  const { projectSize } = params
  const scale = getEffectiveScale(params)

  const center = getTransformCenter(transform, projectSize.width, projectSize.height)
  const canvasLeft = center.x - transform.width / 2
  const canvasTop = center.y - transform.height / 2

  return {
    left: canvasLeft * scale,
    top: canvasTop * scale,
    width: transform.width * scale,
    height: transform.height * scale,
  }
}

export function getAngleFromCenter(point: Point, center: Point): number {
  return Math.atan2(point.y - center.y, point.x - center.x) * (180 / Math.PI)
}

/** Lift the pointer's atan2 angle onto the turn nearest the last displayed angle. */
export function unwrapRotation(angle: number, previous: number): number {
  return angle + 360 * Math.round((previous - angle) / 360)
}

export function getScaleCursor(handle: string, rotation: number): string {
  const baseAngles: Record<string, number> = {
    e: 0,
    se: 45,
    s: 90,
    sw: 135,
    w: 180,
    nw: 225,
    n: 270,
    ne: 315,
  }

  const baseAngle = baseAngles[handle] ?? 0
  const adjustedAngle = (baseAngle + rotation + 360) % 360

  const cursorIndex = Math.round(adjustedAngle / 45) % 4
  const cursors = ['ew-resize', 'nwse-resize', 'ns-resize', 'nesw-resize']

  return cursors[cursorIndex] ?? 'default'
}
