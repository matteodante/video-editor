import type {
  ResolvedTransform,
  SourceDimensions,
  CanvasSettings,
  TransformProperties,
} from '@/types/transform'
import type {
  TimelineItem,
  VideoItem,
  ImageItem,
  LottieItem,
  CompositionItem,
} from '@/types/timeline'
import { useMediaLibraryStore } from '@/_legacy/runtime/composition-runtime/deps/media-library-store'

function buildCssTransform(rotation: number, transform?: TransformProperties): string | undefined {
  const transforms: string[] = []

  if (rotation !== 0) {
    transforms.push(`rotate(${rotation}deg)`)
  }

  const scaleX = transform?.flipHorizontal ? -1 : 1
  const scaleY = transform?.flipVertical ? -1 : 1
  if (scaleX !== 1 || scaleY !== 1) {
    transforms.push(`scale(${scaleX}, ${scaleY})`)
  }

  return transforms.length > 0 ? transforms.join(' ') : undefined
}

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

export function toTransformStyle(
  resolved: ResolvedTransform,
  canvas: CanvasSettings,
  transform?: TransformProperties,
): React.CSSProperties {
  const centerX = canvas.width / 2
  const centerY = canvas.height / 2

  const left = centerX + resolved.x - resolved.width / 2
  const top = centerY + resolved.y - resolved.height / 2

  const rotation =
    Math.abs(resolved.rotation) < 0.01 ? 0 : Math.round(resolved.rotation * 100) / 100

  return {
    position: 'absolute',
    left,
    top,
    width: resolved.width,
    height: resolved.height,
    transform: buildCssTransform(rotation, transform),
    transformOrigin: `${resolved.anchorX}px ${resolved.anchorY}px`,
    opacity: resolved.opacity,
    borderRadius: resolved.cornerRadius > 0 ? resolved.cornerRadius : undefined,
    willChange: 'transform',
  }
}
