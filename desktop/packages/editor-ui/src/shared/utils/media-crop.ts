import type { CropSettings } from '@/types/transform'

export interface Rect {
  x: number
  y: number
  width: number
  height: number
}

interface CropInsets {
  left: number
  right: number
  top: number
  bottom: number
}

export interface ResolvedCropSettings {
  left: number
  right: number
  top: number
  bottom: number
  softness: number
}

export interface MediaCropLayout {
  mediaRect: Rect
  cropViewportRect: Rect
  viewportRect: Rect
  cropPixels: CropInsets
  crop: ResolvedCropSettings
  softnessPixels: number
  featherPixels: CropInsets
}

export type MediaCropFitMode = 'contain' | 'cover' | 'fill'

export function resolveMediaCropFitMode(
  item: {
    type?: string
    fit?: 'contain' | 'cover' | 'stretch'
    transform?: { aspectRatioLocked?: boolean }
  },
  currentAspectRatioLocked?: boolean,
): MediaCropFitMode {
  if (item.type === 'composition') return 'fill'
  if (item.fit === 'cover') return 'cover'
  if (item.fit === 'stretch') return 'fill'
  if (item.fit === 'contain') return 'contain'
  if (currentAspectRatioLocked === false || item.transform?.aspectRatioLocked === false) {
    return 'fill'
  }
  return 'contain'
}

const MAX_EDGE_SUM = 0.999

function clamp01(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0
  if (value >= 1) return 1
  return value
}

function clampSigned01(value: number): number {
  if (!Number.isFinite(value)) return 0
  if (value <= -1) return -1
  if (value >= 1) return 1
  return value
}

function clampAxisPair(start: number, end: number): [number, number] {
  const total = start + end
  if (total <= MAX_EDGE_SUM) {
    return [start, end]
  }

  if (total <= 0) {
    return [0, 0]
  }

  const scale = MAX_EDGE_SUM / total
  return [start * scale, end * scale]
}

function clampFeatherAxis(start: number, end: number, dimension: number): [number, number] {
  if (!Number.isFinite(dimension) || dimension <= 0) {
    return [0, 0]
  }

  const clampedStart = Math.max(0, Math.min(start, dimension))
  const clampedEnd = Math.max(0, Math.min(end, dimension))
  const total = clampedStart + clampedEnd
  if (total <= dimension) {
    return [clampedStart, clampedEnd]
  }

  if (total <= 0) {
    return [0, 0]
  }

  const scale = dimension / total
  return [clampedStart * scale, clampedEnd * scale]
}

export function getCropSoftnessReferenceDimension(width: number, height: number): number {
  const safeWidth = Number.isFinite(width) && width > 0 ? width : 0
  const safeHeight = Number.isFinite(height) && height > 0 ? height : 0
  if (safeWidth === 0 || safeHeight === 0) {
    return Math.max(safeWidth, safeHeight)
  }
  return Math.min(safeWidth, safeHeight)
}

export function resolveCropSettings(crop?: CropSettings): ResolvedCropSettings {
  const [left, right] = clampAxisPair(clamp01(crop?.left ?? 0), clamp01(crop?.right ?? 0))
  const [top, bottom] = clampAxisPair(clamp01(crop?.top ?? 0), clamp01(crop?.bottom ?? 0))
  const softness = clampSigned01(crop?.softness ?? 0)

  return { left, right, top, bottom, softness }
}

export function normalizeCropSettings(crop?: CropSettings): CropSettings | undefined {
  if (!crop) return undefined

  // Persist independent base values. Only resolveCropSettings can constrain a pair,
  // after keyframes have replaced either (or both) of its edges.
  const normalized = {
    left: clamp01(crop.left ?? 0),
    right: clamp01(crop.right ?? 0),
    top: clamp01(crop.top ?? 0),
    bottom: clamp01(crop.bottom ?? 0),
    softness: clampSigned01(crop.softness ?? 0),
    ...(crop.refit === undefined ? {} : { refit: crop.refit }),
  }
  // A keyframe can supply the only visible edge. Keep its base softness across edits.
  if (
    normalized.left === 0 &&
    normalized.right === 0 &&
    normalized.top === 0 &&
    normalized.bottom === 0 &&
    normalized.softness === 0 &&
    normalized.refit === undefined
  ) {
    return undefined
  }

  return normalized
}

export function clampCropEdgePixels(pixels: number, dimension: number, opposite: number): number {
  if (!Number.isFinite(pixels) || !Number.isFinite(dimension) || dimension <= 0) return 0
  const maxRatio = Math.min(MAX_EDGE_SUM, 1 - 1 / dimension) - clamp01(opposite)
  const maxPixels = Math.floor(maxRatio * dimension + 1e-8)
  return Math.max(0, Math.min(maxPixels, Math.round(pixels)))
}

export function cropRatioToPixels(ratio: number | undefined, dimension: number): number {
  if (!Number.isFinite(dimension) || dimension <= 0) return 0
  return clamp01(ratio ?? 0) * dimension
}

export function cropPixelsToRatio(pixels: number, dimension: number): number {
  if (!Number.isFinite(dimension) || dimension <= 0) return 0
  return clamp01(pixels / dimension)
}

export function cropSignedRatioToPixels(ratio: number | undefined, dimension: number): number {
  if (!Number.isFinite(dimension) || dimension <= 0) return 0
  return clampSigned01(ratio ?? 0) * dimension
}

export function cropSignedPixelsToRatio(pixels: number, dimension: number): number {
  if (!Number.isFinite(dimension) || dimension <= 0) return 0
  return clampSigned01(pixels / dimension)
}

function calculateContainedRect(
  sourceWidth: number,
  sourceHeight: number,
  containerWidth: number,
  containerHeight: number,
): Rect {
  if (
    !Number.isFinite(sourceWidth) ||
    sourceWidth <= 0 ||
    !Number.isFinite(sourceHeight) ||
    sourceHeight <= 0 ||
    !Number.isFinite(containerWidth) ||
    containerWidth <= 0 ||
    !Number.isFinite(containerHeight) ||
    containerHeight <= 0
  ) {
    return {
      x: 0,
      y: 0,
      width: Math.max(0, containerWidth),
      height: Math.max(0, containerHeight),
    }
  }

  const fitScale = Math.min(containerWidth / sourceWidth, containerHeight / sourceHeight)
  const width = sourceWidth * fitScale
  const height = sourceHeight * fitScale

  return {
    x: (containerWidth - width) / 2,
    y: (containerHeight - height) / 2,
    width,
    height,
  }
}

function calculateCoveredRect(
  sourceWidth: number,
  sourceHeight: number,
  containerWidth: number,
  containerHeight: number,
): Rect {
  if (
    !Number.isFinite(sourceWidth) ||
    sourceWidth <= 0 ||
    !Number.isFinite(sourceHeight) ||
    sourceHeight <= 0 ||
    !Number.isFinite(containerWidth) ||
    containerWidth <= 0 ||
    !Number.isFinite(containerHeight) ||
    containerHeight <= 0
  ) {
    return {
      x: 0,
      y: 0,
      width: Math.max(0, containerWidth),
      height: Math.max(0, containerHeight),
    }
  }

  const fitScale = Math.max(containerWidth / sourceWidth, containerHeight / sourceHeight)
  const width = sourceWidth * fitScale
  const height = sourceHeight * fitScale

  return {
    x: (containerWidth - width) / 2,
    y: (containerHeight - height) / 2,
    width,
    height,
  }
}

function isPositiveFinite(value: number): boolean {
  return Number.isFinite(value) && value > 0
}

function calculateRefitMediaRect(
  sourceWidth: number,
  sourceHeight: number,
  containerWidth: number,
  containerHeight: number,
  resolvedCrop: ResolvedCropSettings,
  fitMode: MediaCropFitMode,
): Rect {
  const remainingW = Math.max(1e-6, 1 - resolvedCrop.left - resolvedCrop.right)
  const remainingH = Math.max(1e-6, 1 - resolvedCrop.top - resolvedCrop.bottom)
  const croppedW = sourceWidth * remainingW
  const croppedH = sourceHeight * remainingH
  const fitted =
    fitMode === 'cover'
      ? calculateCoveredRect(croppedW, croppedH, containerWidth, containerHeight)
      : calculateContainedRect(croppedW, croppedH, containerWidth, containerHeight)
  const scale = fitted.width / croppedW
  return {
    x: fitted.x - sourceWidth * resolvedCrop.left * scale,
    y: fitted.y - sourceHeight * resolvedCrop.top * scale,
    width: sourceWidth * scale,
    height: sourceHeight * scale,
  }
}

function resolveMediaRect(
  sourceWidth: number,
  sourceHeight: number,
  containerWidth: number,
  containerHeight: number,
  crop: CropSettings | undefined,
  resolvedCrop: ResolvedCropSettings,
  fitMode: MediaCropFitMode,
): Rect {
  const validDims = [sourceWidth, sourceHeight, containerWidth, containerHeight].every(
    isPositiveFinite,
  )
  if (crop?.refit === true && validDims) {
    return calculateRefitMediaRect(
      sourceWidth,
      sourceHeight,
      containerWidth,
      containerHeight,
      resolvedCrop,
      fitMode,
    )
  }
  if (fitMode === 'fill') {
    return {
      x: 0,
      y: 0,
      width: Math.max(0, containerWidth),
      height: Math.max(0, containerHeight),
    }
  }
  if (fitMode === 'cover') {
    return calculateCoveredRect(sourceWidth, sourceHeight, containerWidth, containerHeight)
  }
  return calculateContainedRect(sourceWidth, sourceHeight, containerWidth, containerHeight)
}

export function calculateMediaCropLayout(
  sourceWidth: number,
  sourceHeight: number,
  containerWidth: number,
  containerHeight: number,
  crop?: CropSettings,
  fitMode: MediaCropFitMode = 'contain',
): MediaCropLayout {
  const resolvedCrop = resolveCropSettings(crop)
  const mediaRect = resolveMediaRect(
    sourceWidth,
    sourceHeight,
    containerWidth,
    containerHeight,
    crop,
    resolvedCrop,
    fitMode,
  )

  const cropPixels: CropInsets = {
    left: mediaRect.width * resolvedCrop.left,
    right: mediaRect.width * resolvedCrop.right,
    top: mediaRect.height * resolvedCrop.top,
    bottom: mediaRect.height * resolvedCrop.bottom,
  }

  const rawCropViewportRect = {
    x: mediaRect.x + cropPixels.left,
    y: mediaRect.y + cropPixels.top,
    width: Math.max(0, mediaRect.width - cropPixels.left - cropPixels.right),
    height: Math.max(0, mediaRect.height - cropPixels.top - cropPixels.bottom),
  }
  const clampToBox = (x: number, y: number, r: number, b: number): Rect => {
    const bx = Math.max(0, x)
    const by = Math.max(0, y)
    const br = Math.min(Math.max(0, containerWidth), r)
    const bb = Math.min(Math.max(0, containerHeight), b)
    return { x: bx, y: by, width: Math.max(0, br - bx), height: Math.max(0, bb - by) }
  }
  const cropViewportRect =
    fitMode === 'cover'
      ? clampToBox(
          rawCropViewportRect.x,
          rawCropViewportRect.y,
          rawCropViewportRect.x + rawCropViewportRect.width,
          rawCropViewportRect.y + rawCropViewportRect.height,
        )
      : rawCropViewportRect
  const rawSoftnessPixels = cropSignedRatioToPixels(
    resolvedCrop.softness,
    getCropSoftnessReferenceDimension(mediaRect.width, mediaRect.height),
  )
  const softnessPixels = Math.abs(rawSoftnessPixels)
  const outerExpansion: CropInsets =
    rawSoftnessPixels > 0
      ? {
          left: cropPixels.left > 0 ? Math.min(softnessPixels, cropPixels.left) : 0,
          right: cropPixels.right > 0 ? Math.min(softnessPixels, cropPixels.right) : 0,
          top: cropPixels.top > 0 ? Math.min(softnessPixels, cropPixels.top) : 0,
          bottom: cropPixels.bottom > 0 ? Math.min(softnessPixels, cropPixels.bottom) : 0,
        }
      : { left: 0, right: 0, top: 0, bottom: 0 }
  const rawVpX = cropViewportRect.x - outerExpansion.left
  const rawVpY = cropViewportRect.y - outerExpansion.top
  const rawVpR =
    rawVpX + Math.max(0, cropViewportRect.width + outerExpansion.left + outerExpansion.right)
  const rawVpB =
    rawVpY + Math.max(0, cropViewportRect.height + outerExpansion.top + outerExpansion.bottom)
  const viewportRect =
    fitMode === 'cover'
      ? clampToBox(rawVpX, rawVpY, rawVpR, rawVpB)
      : {
          x: Math.floor(rawVpX),
          y: Math.floor(rawVpY),
          width: Math.ceil(rawVpR) - Math.floor(rawVpX),
          height: Math.ceil(rawVpB) - Math.floor(rawVpY),
        }
  const featherInput: CropInsets = {
    left: cropPixels.left > 0 ? (rawSoftnessPixels > 0 ? outerExpansion.left : softnessPixels) : 0,
    right:
      cropPixels.right > 0 ? (rawSoftnessPixels > 0 ? outerExpansion.right : softnessPixels) : 0,
    top: cropPixels.top > 0 ? (rawSoftnessPixels > 0 ? outerExpansion.top : softnessPixels) : 0,
    bottom:
      cropPixels.bottom > 0 ? (rawSoftnessPixels > 0 ? outerExpansion.bottom : softnessPixels) : 0,
  }
  const [leftFeather, rightFeather] = clampFeatherAxis(
    featherInput.left,
    featherInput.right,
    viewportRect.width,
  )
  const [topFeather, bottomFeather] = clampFeatherAxis(
    featherInput.top,
    featherInput.bottom,
    viewportRect.height,
  )
  const featherPixels: CropInsets = {
    left: leftFeather,
    right: rightFeather,
    top: topFeather,
    bottom: bottomFeather,
  }

  return {
    mediaRect,
    cropViewportRect,
    viewportRect,
    cropPixels,
    crop: resolvedCrop,
    softnessPixels,
    featherPixels,
  }
}
