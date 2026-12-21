import type {
  ResolvedTransform,
  SourceDimensions,
  CanvasSettings,
} from '@/types/transform'
import type {
  TimelineItem,
  VideoItem,
  ImageItem,
  LottieItem,
  CompositionItem,
} from '@/types/timeline'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'

export function resolveTransform(
  item: TimelineItem,
  canvas: CanvasSettings,
  sourceDimensions?: SourceDimensions,
): ResolvedTransform {
  const transform = item.transform

  const sourceWidth = sourceDimensions?.width ?? canvas.width
  const sourceHeight = sourceDimensions?.height ?? canvas.height

  const scaleX = canvas.width / sourceWidth
  const scaleY = canvas.height / sourceHeight
  const fitScale = Math.min(scaleX, scaleY)

  const defaultWidth = sourceWidth * fitScale
  const defaultHeight = sourceHeight * fitScale

  const width = transform?.width ?? defaultWidth
  const height = transform?.height ?? defaultHeight
  const anchorX = transform?.anchorX ?? width / 2
  const anchorY = transform?.anchorY ?? height / 2

  return {
    x: transform?.x ?? 0,
    y: transform?.y ?? 0,
    width,
    height,
    anchorX,
    anchorY,
    rotation: transform?.rotation ?? 0,
    ...(transform?.flipHorizontal && { flipHorizontal: true }),
    ...(transform?.flipVertical && { flipVertical: true }),
    opacity: transform?.opacity ?? 1,
    cornerRadius: transform?.cornerRadius ?? 0,
  }
}

export function getSourceDimensions(item: TimelineItem): SourceDimensions | undefined {
  if (item.type === 'video') {
    const videoItem = item as VideoItem
    if (videoItem.sourceWidth && videoItem.sourceHeight) {
      return { width: videoItem.sourceWidth, height: videoItem.sourceHeight }
    }
    if (videoItem.mediaId) {
      const media = useMediaLibraryStore.getState().mediaById[videoItem.mediaId]
      if (media?.width && media?.height) {
        return { width: media.width, height: media.height }
      }
    }
  }
  if (item.type === 'image' || item.type === 'lottie') {
    const visualItem = item as ImageItem | LottieItem
    if (visualItem.sourceWidth && visualItem.sourceHeight) {
      return { width: visualItem.sourceWidth, height: visualItem.sourceHeight }
    }
    if (visualItem.mediaId) {
      const media = useMediaLibraryStore.getState().mediaById[visualItem.mediaId]
      if (media?.width && media?.height) {
        return { width: media.width, height: media.height }
      }
    }
  }
  if (item.type === 'composition') {
    const compItem = item as CompositionItem
    if (compItem.compositionWidth && compItem.compositionHeight) {
      return { width: compItem.compositionWidth, height: compItem.compositionHeight }
    }
    return undefined
  }
  return undefined
}

