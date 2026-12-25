import type { AudioItem, GltfItem, ImageItem, LottieItem, TimelineItem, VideoItem } from '@/types/timeline'
import { ratesEqual, secondsToFrame, timelineFramesForSource, toRate } from '@/studio/time'
import { timelineToSourceFrames } from './source-calculations'
import { computeInitialTransform } from './transform-init'

export type MediaTimelineItemType = 'video' | 'audio' | 'image' | 'lottie' | 'gltf'

export interface MediaTimelinePlacement {
  trackId: string
  from: number
  durationInFrames?: number
}

export interface LinkedMediaTimelinePlacement {
  primary: MediaTimelinePlacement
  linkedAudio?: MediaTimelinePlacement
}

interface MediaSourceTiming {
  sourceFps: number
  sourceStart: number
  sourceEnd: number
  sourceDuration: number
  durationInFrames: number
}

interface TimelineMediaMetadata {
  duration: number
  fps?: number
  width?: number
  height?: number
}

interface TimelineBaseItem {
  id: string
  trackId: string
  from: number
  durationInFrames: number
  label: string
  mediaId: string
  originId: string
  linkedGroupId?: string
  sourceStart: number
  sourceEnd: number
  sourceDuration: number
  sourceFps: number
  trimStart: number
  trimEnd: number
}

function getMediaSourceTiming(params: {
  media: Pick<TimelineMediaMetadata, 'duration' | 'fps'>
  mediaType: MediaTimelineItemType
  projectFps: number
  sourceStart?: number
  sourceEnd?: number
  durationInFrames?: number
  fallbackSourceFps?: number
}): MediaSourceTiming {
  const { media, mediaType, projectFps, sourceStart = 0, fallbackSourceFps = projectFps } = params
  const sourceFps =
    media.fps !== undefined && Number.isFinite(media.fps) && media.fps > 0
      ? media.fps
      : fallbackSourceFps
  const projectRate = toRate(projectFps)
  const sourceRate = toRate(sourceFps)
  const sourceDuration =
    mediaType === 'image'
      ? Math.max(1, secondsToFrame(projectRate, 3))
      : Math.max(1, secondsToFrame(sourceRate, media.duration))
  const sourceEnd =
    params.sourceEnd ??
    (params.durationInFrames !== undefined
      ? Math.min(
          sourceDuration,
          sourceStart + timelineToSourceFrames(params.durationInFrames, 1, projectFps, sourceFps),
        )
      : sourceDuration)
  const sourceFrames = sourceEnd - sourceStart
  const durationInFrames =
    params.durationInFrames ??
    (ratesEqual(sourceRate, projectRate)
      ? sourceFrames
      : Math.max(1, timelineFramesForSource(Math.max(0, sourceFrames), sourceRate, projectRate, 1)))

  return {
    sourceFps,
    sourceStart,
    sourceEnd,
    sourceDuration,
    durationInFrames,
  }
}

function buildTimelineBaseItem(params: {
  media: Pick<TimelineMediaMetadata, 'duration' | 'fps'>
  mediaId: string
  mediaType: MediaTimelineItemType
  label: string
  projectFps: number
  placement: MediaTimelinePlacement
  originId: string
  linkedGroupId?: string
  sourceStart?: number
  sourceEnd?: number
  fallbackSourceFps?: number
}): TimelineBaseItem {
  const timing = getMediaSourceTiming({
    media: params.media,
    mediaType: params.mediaType,
    projectFps: params.projectFps,
    sourceStart: params.sourceStart,
    sourceEnd: params.sourceEnd,
    durationInFrames: params.placement.durationInFrames,
    fallbackSourceFps: params.fallbackSourceFps,
  })

  return {
    id: crypto.randomUUID(),
    trackId: params.placement.trackId,
    from: params.placement.from,
    durationInFrames: timing.durationInFrames,
    label: params.label,
    mediaId: params.mediaId,
    originId: params.originId,
    linkedGroupId: params.linkedGroupId,
    sourceStart: timing.sourceStart,
    sourceEnd: timing.sourceEnd,
    sourceDuration: timing.sourceDuration,
    sourceFps: timing.sourceFps,
    trimStart: 0,
    trimEnd: 0,
  }
}

export function buildMediaTimelineItem(params: {
  media: TimelineMediaMetadata
  mediaId: string
  mediaType: MediaTimelineItemType
  label: string
  projectFps: number
  blobUrl: string
  thumbnailUrl?: string | null
  canvasWidth: number
  canvasHeight: number
  placement: MediaTimelinePlacement
  originId: string
  linkedGroupId?: string
  sourceStart?: number
  sourceEnd?: number
  fallbackSourceFps?: number
}): TimelineItem {
  const baseItem = buildTimelineBaseItem(params)

  if (params.mediaType === 'audio') {
    return {
      ...baseItem,
      type: 'audio',
      src: params.blobUrl,
    } as AudioItem
  }

  const sourceWidth = params.media.width || params.canvasWidth
  const sourceHeight = params.media.height || params.canvasHeight
  const visualFields = {
    src: params.blobUrl,
    thumbnailUrl: params.thumbnailUrl || undefined,
    sourceWidth: params.media.width || undefined,
    sourceHeight: params.media.height || undefined,
    transform: computeInitialTransform(
      sourceWidth,
      sourceHeight,
      params.canvasWidth,
      params.canvasHeight,
    ),
  }

  if (params.mediaType === 'video') {
    return {
      ...baseItem,
      type: 'video',
      ...visualFields,
    } as VideoItem
  }

  if (params.mediaType === 'lottie') {
    const frameRate = params.media.fps || 30
    return {
      ...baseItem,
      type: 'lottie',
      ...visualFields,
      frameRate,
      totalFrames: Math.max(1, Math.round((params.media.duration || 0) * frameRate)),
      loop: true,
    } as LottieItem
  }

  if (params.mediaType === 'gltf') {
    return {
      ...baseItem,
      type: 'gltf',
      mediaId: params.mediaId,
      src: params.blobUrl,
      thumbnailUrl: params.thumbnailUrl ?? undefined,
      scale: 1,
      iblIntensity: 1,
      castsShadows: true,
      receivesShadows: true,
      transform3d: {
        is3d: true,
        position: [0, 0, 0],
        scale: [100, 100, 100],
        anchor: [0, 0, 0],
        rotation: [0, 0, 0],
        orientation: [0, 0, 0],
      },
    } as GltfItem
  }

  return {
    ...baseItem,
    type: 'image',
    ...visualFields,
  } as ImageItem
}

export function buildMediaTimelineItems(params: {
  media: TimelineMediaMetadata
  mediaId: string
  mediaType: MediaTimelineItemType
  label: string
  projectFps: number
  blobUrl: string
  thumbnailUrl?: string | null
  canvasWidth: number
  canvasHeight: number
  placements: LinkedMediaTimelinePlacement
  linkVideoAudio?: boolean
  sourceStart?: number
  sourceEnd?: number
  fallbackSourceFps?: number
  createLinkedGroupId?: boolean
}): TimelineItem[] {
  const originId = crypto.randomUUID()
  const linkedGroupId =
    params.mediaType === 'video' && (params.linkVideoAudio || params.createLinkedGroupId)
      ? crypto.randomUUID()
      : undefined
  const primaryItem = buildMediaTimelineItem({
    ...params,
    placement: params.placements.primary,
    originId,
    linkedGroupId,
  })

  if (params.mediaType !== 'video' || !params.linkVideoAudio || !params.placements.linkedAudio) {
    return [primaryItem]
  }

  const linkedAudio = buildMediaTimelineItem({
    ...params,
    mediaType: 'audio',
    thumbnailUrl: null,
    placement: params.placements.linkedAudio,
    originId,
    linkedGroupId,
  })

  return [primaryItem, linkedAudio]
}
