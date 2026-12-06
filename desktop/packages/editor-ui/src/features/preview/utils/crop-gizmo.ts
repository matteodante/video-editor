import type { CropSettings } from '@/types/transform'
import {
  resolveCropSettings,
  type Rect,
  type ResolvedCropSettings,
} from '@/shared/utils/media-crop'
import type { Point } from '../types/gizmo'

export type CropEdge = 'left' | 'right' | 'top' | 'bottom'

export const CROP_EDGE_PROPERTY = {
  left: 'cropLeft',
  right: 'cropRight',
  top: 'cropTop',
  bottom: 'cropBottom',
} as const

const MIN_VISIBLE_RATIO = 0.001

export function calculateCropFromDrag({
  edge,
  startCrop,
  startPoint,
  currentPoint,
  rotation,
  flipHorizontal = false,
  flipVertical = false,
  mediaRect,
  sourceDimension,
}: {
  edge: CropEdge
  startCrop: CropSettings | undefined
  startPoint: Point
  currentPoint: Point
  rotation: number
  flipHorizontal?: boolean
  flipVertical?: boolean
  mediaRect: Rect
  sourceDimension: number
}): ResolvedCropSettings {
  const crop = resolveCropSettings(startCrop)
  const radians = (rotation * Math.PI) / 180
  const cos = Math.cos(radians)
  const sin = Math.sin(radians)
  const worldDeltaX = currentPoint.x - startPoint.x
  const worldDeltaY = currentPoint.y - startPoint.y

  const rawLocalDeltaX = worldDeltaX * cos + worldDeltaY * sin
  const rawLocalDeltaY = -worldDeltaX * sin + worldDeltaY * cos
  const localDeltaX = flipHorizontal ? -rawLocalDeltaX : rawLocalDeltaX
  const localDeltaY = flipVertical ? -rawLocalDeltaY : rawLocalDeltaY
  const horizontal = edge === 'left' || edge === 'right'
  const dimension = horizontal ? mediaRect.width : mediaRect.height
  if (
    !Number.isFinite(dimension) ||
    dimension <= 0 ||
    !Number.isFinite(sourceDimension) ||
    sourceDimension <= 0
  ) {
    return crop
  }

  const opposite =
    edge === 'left'
      ? crop.right
      : edge === 'right'
        ? crop.left
        : edge === 'top'
          ? crop.bottom
          : crop.top
  const signedDelta =
    edge === 'left'
      ? localDeltaX
      : edge === 'right'
        ? -localDeltaX
        : edge === 'top'
          ? localDeltaY
          : -localDeltaY
  const startInset = crop[edge] * dimension
  const maxInset = Math.max(0, (1 - opposite - MIN_VISIBLE_RATIO) * dimension)
  const nextInset = Math.min(maxInset, Math.max(0, startInset + signedDelta))
  const requestedSourcePixels = Math.round((nextInset / dimension) * sourceDimension)
  const maxSourcePixels = Math.max(0, Math.floor((1 - opposite) * sourceDimension) - 1)
  const nextSourcePixels = Math.min(maxSourcePixels, Math.max(0, requestedSourcePixels))

  return { ...crop, [edge]: nextSourcePixels / sourceDimension }
}
