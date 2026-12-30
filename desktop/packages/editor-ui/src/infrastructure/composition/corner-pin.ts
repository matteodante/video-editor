import type { TimelineItemCornerPin } from '@/types/timeline'
import type { CropSettings } from '@/types/transform'
import {
  calculateMediaCropLayout,
  type MediaCropFitMode,
  type Rect,
} from '@/shared/utils/media-crop'

export interface CornerPinOffsets {
  topLeft: [number, number]
  topRight: [number, number]
  bottomRight: [number, number]
  bottomLeft: [number, number]
}

export interface CornerPinTargetRectOptions {
  sourceWidth?: number
  sourceHeight?: number
  crop?: CropSettings
  fitMode?: MediaCropFitMode
}

export function hasCornerPin(pin: CornerPinOffsets | undefined): boolean {
  if (!pin) return false
  return (
    pin.topLeft[0] !== 0 ||
    pin.topLeft[1] !== 0 ||
    pin.topRight[0] !== 0 ||
    pin.topRight[1] !== 0 ||
    pin.bottomRight[0] !== 0 ||
    pin.bottomRight[1] !== 0 ||
    pin.bottomLeft[0] !== 0 ||
    pin.bottomLeft[1] !== 0
  )
}

export function resolveCornerPinForSize(
  pin: TimelineItemCornerPin | undefined,
  width: number,
  height: number,
): CornerPinOffsets | undefined {
  if (!pin) return undefined

  const referenceWidth =
    pin.referenceWidth && pin.referenceWidth > 1e-6 ? pin.referenceWidth : width
  const referenceHeight =
    pin.referenceHeight && pin.referenceHeight > 1e-6 ? pin.referenceHeight : height
  const scaleX = referenceWidth > 1e-6 ? width / referenceWidth : 1
  const scaleY = referenceHeight > 1e-6 ? height / referenceHeight : 1
  const scaleCorner = ([x, y]: [number, number]): [number, number] => [x * scaleX, y * scaleY]

  return {
    topLeft: scaleCorner(pin.topLeft),
    topRight: scaleCorner(pin.topRight),
    bottomRight: scaleCorner(pin.bottomRight),
    bottomLeft: scaleCorner(pin.bottomLeft),
  }
}

export function withCornerPinReferenceSize(
  pin: TimelineItemCornerPin,
  width: number,
  height: number,
): TimelineItemCornerPin {
  return {
    ...pin,
    // A live edit already carries the evaluated media size. The document builders
    // only know the static box, which may differ after animation or parenting.
    referenceWidth: pin.referenceWidth ?? (width > 0 ? width : undefined),
    referenceHeight: pin.referenceHeight ?? (height > 0 ? height : undefined),
  }
}

export function resolveCornerPinTargetRect(
  containerWidth: number,
  containerHeight: number,
  options?: CornerPinTargetRectOptions,
): Rect {
  if (
    options?.sourceWidth !== undefined &&
    options.sourceWidth > 0 &&
    options.sourceHeight !== undefined &&
    options.sourceHeight > 0
  ) {
    const layout = calculateMediaCropLayout(
      options.sourceWidth,
      options.sourceHeight,
      containerWidth,
      containerHeight,
      options.crop,
      options.fitMode,
    )
    return options.fitMode === 'cover' ? layout.viewportRect : layout.mediaRect
  }

  return {
    x: 0,
    y: 0,
    width: containerWidth,
    height: containerHeight,
  }
}

