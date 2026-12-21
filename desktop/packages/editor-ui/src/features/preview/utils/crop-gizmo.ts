import type { CropSettings } from '@/types/transform'
import {
  clampCropEdgePixels,
  resolveCropSettings,
  type Rect,
  type ResolvedCropSettings,
} from '@/shared/utils/media-crop'
import { useGizmoStore } from '../stores/gizmo-store'
import type { Point, Transform } from '../types/gizmo'

export type CropEdge = 'left' | 'right' | 'top' | 'bottom'

export const CROP_EDGE_PROPERTY = {
  left: 'cropLeft',
  right: 'cropRight',
  top: 'cropTop',
  bottom: 'cropBottom',
} as const

export function clearCropPreview(itemId: string, expected: CropSettings) {
  const store = useGizmoStore.getState()
  const preview = store.preview?.[itemId]
  if (preview?.properties?.crop !== expected) return

  const { properties, ...rest } = preview
  const { crop: _crop, ...otherProperties } = properties
  if (Object.keys(otherProperties).length) {
    store.replaceItemPreview(itemId, { ...rest, properties: otherProperties })
  } else {
    store.replaceItemPreview(itemId, Object.keys(rest).length ? rest : null)
  }
}

export function sourceCropEdge(edge: CropEdge, flipHorizontal: boolean, flipVertical: boolean) {
  if (edge === 'left' || edge === 'right') {
    return flipHorizontal ? (edge === 'left' ? 'right' : 'left') : edge
  }
  return flipVertical ? (edge === 'top' ? 'bottom' : 'top') : edge
}

// The parent already rotates the handles. Mirror in local space around the same anchor as Rust.
export function cropHandleRect(
  rect: Rect,
  transform: Transform,
  flipHorizontal: boolean,
  flipVertical: boolean,
  scale: number,
) {
  const anchorX = transform.anchorX ?? transform.width / 2
  const anchorY = transform.anchorY ?? transform.height / 2
  return {
    left: (flipHorizontal ? 2 * anchorX - rect.x - rect.width : rect.x) * scale,
    top: (flipVertical ? 2 * anchorY - rect.y - rect.height : rect.y) * scale,
    width: rect.width * scale,
    height: rect.height * scale,
  }
}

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
  if (Math.abs(signedDelta) < 1e-8) return crop
  const startInset = crop[edge] * dimension
  const requestedSourcePixels = ((startInset + signedDelta) / dimension) * sourceDimension
  const nextSourcePixels = clampCropEdgePixels(requestedSourcePixels, sourceDimension, opposite)

  return { ...crop, [edge]: nextSourcePixels / sourceDimension }
}
