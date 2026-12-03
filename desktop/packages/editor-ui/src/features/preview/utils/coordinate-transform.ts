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

export function getTransformCenter(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
): Point {
  return {
    x: canvasWidth / 2 + transform.x,
    y: canvasHeight / 2 + transform.y,
  }
}

export function getTransformAnchor(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
): Point {
  const center = getTransformCenter(transform, canvasWidth, canvasHeight)
  const left = center.x - transform.width / 2
  const top = center.y - transform.height / 2

  return {
    x: left + (transform.anchorX ?? transform.width / 2),
    y: top + (transform.anchorY ?? transform.height / 2),
  }
}

export function getScreenTransformOrigin(transform: Transform, params: CoordinateParams): string {
  const scale = getEffectiveScale(params)
  return `${(transform.anchorX ?? transform.width / 2) * scale}px ${(transform.anchorY ?? transform.height / 2) * scale}px`
}

export function transformToScreenBounds(
  transform: Transform,
  params: CoordinateParams,
): { left: number; top: number; width: number; height: number } {
  const { projectSize } = params
  const scale = getEffectiveScale(params)

  const canvasCenterX = projectSize.width / 2
  const canvasCenterY = projectSize.height / 2

  const canvasLeft = canvasCenterX + transform.x - transform.width / 2
  const canvasTop = canvasCenterY + transform.y - transform.height / 2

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
