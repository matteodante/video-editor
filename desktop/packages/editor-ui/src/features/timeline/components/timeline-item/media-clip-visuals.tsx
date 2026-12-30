import { Suspense, lazy, memo, useCallback, useMemo } from 'react'
import type { TimelineItem } from '@/types/timeline'
import { useSettingsStore } from '@/features/timeline/deps/settings'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useClipVisibility } from '../../hooks/use-clip-visibility'
import { useTimelineContentPixelsPerSecond } from '../../contexts/timeline-zoom-context'
import { isGifUrl, isWebpUrl } from '@/shared/utils/media-utils'
import { clipSourceOffsetSeconds } from '@/studio/speed'

export const WAVEFORM_MIN_WIDTH_PX = 12
export const FILMSTRIP_MIN_WIDTH_PX = 20

export const LazyClipFilmstrip = lazy(() =>
  import('../clip-filmstrip').then((module) => ({
    default: module.ClipFilmstrip,
  })),
)
const LazyImageFilmstrip = lazy(() =>
  import('../clip-filmstrip/image-filmstrip').then((module) => ({
    default: module.ImageFilmstrip,
  })),
)
const LazyClipWaveform = lazy(() =>
  import('../clip-waveform').then((module) => ({
    default: module.ClipWaveform,
  })),
)
export const RENDER_BUFFER = 1.03

export interface ClipContentProps {
  item: TimelineItem
  clipLeftFrames: number
  clipWidthFrames: number
  fps: number
  isCompactWidth?: boolean
  isLinked?: boolean
  preferImmediateRendering?: boolean
  audioWaveformScale?: number
  linkedSyncOffsetFrames?: number | null
  isDetailEligible?: boolean
}

export type MediaTimelineItem = Extract<TimelineItem, { type: 'video' | 'audio' | 'image' }> & {
  mediaId: string
}

interface MediaClipGeometry {
  clipWidth: number
  renderWidth: number
  pixelsPerSecond: number
  showVisualContent: boolean
  clipVisibility: ReturnType<typeof useClipVisibility>
}

function useMediaClipGeometry({
  clipLeftFrames,
  clipWidthFrames,
  fps,
  preferImmediateRendering,
  minVisualWidthPx,
}: Pick<
  ClipContentProps,
  'clipLeftFrames' | 'clipWidthFrames' | 'fps' | 'preferImmediateRendering'
> & {
  minVisualWidthPx: number
}): MediaClipGeometry {
  const pixelsPerSecond = useTimelineContentPixelsPerSecond(preferImmediateRendering)
  const clipLeftPx = useMemo(
    () => (fps > 0 ? (clipLeftFrames / fps) * pixelsPerSecond : 0),
    [clipLeftFrames, fps, pixelsPerSecond],
  )
  const clipWidth = useMemo(
    () => Math.max(0, fps > 0 ? (clipWidthFrames / fps) * pixelsPerSecond : 0),
    [clipWidthFrames, fps, pixelsPerSecond],
  )
  const clipVisibility = useClipVisibility(clipLeftPx, clipWidth, pixelsPerSecond)

  return {
    clipWidth,
    renderWidth: Math.ceil(clipWidth * RENDER_BUFFER),
    pixelsPerSecond,
    showVisualContent: clipWidth >= minVisualWidthPx,
    clipVisibility,
  }
}

interface MediaSourceTiming {
  sourceStart: number
  sourceEnd: number | undefined
  sourceDuration: number
  trimStart: number
  speed: number
  isReversed: boolean
  sourceOffsetAt: ((clipSeconds: number) => number) | undefined
}

function useMediaSourceTiming(item: MediaTimelineItem, fps: number): MediaSourceTiming {
  const sourceFps = useMediaLibraryStore(
    useCallback(
      (s) => {
        const media = s.mediaById[item.mediaId]
        return media?.fps || fps
      },
      [item.mediaId, fps],
    ),
  )
  const mediaDuration = useMediaLibraryStore(
    useCallback((s) => s.mediaById[item.mediaId]?.duration || 0, [item.mediaId]),
  )
  const sourceDurationFrames = Math.max(1, item.sourceDuration ?? item.durationInFrames)
  const sourceStartFrames = Math.max(0, item.sourceStart ?? 0)
  const sourceDuration = mediaDuration > 0 ? mediaDuration : sourceDurationFrames / sourceFps
  const sourceStart =
    mediaDuration > 0
      ? (sourceStartFrames / sourceDurationFrames) * mediaDuration
      : sourceStartFrames / sourceFps
  const sourceEndFrames = item.sourceEnd
  const sourceEnd =
    sourceEndFrames === undefined
      ? undefined
      : mediaDuration > 0
        ? (sourceEndFrames / sourceDurationFrames) * mediaDuration
        : sourceEndFrames / sourceFps

  const { type, speedCurve, sourceFrameOffset, speed, isReversed } = item
  const sourceOffsetAt = useMemo(
    () =>
      clipSourceOffsetSeconds(
        { type, speedCurve, sourceFrameOffset, sourceFps: item.sourceFps, speed, isReversed },
        fps,
      ),
    [type, speedCurve, sourceFrameOffset, item.sourceFps, speed, isReversed, fps],
  )

  return {
    sourceStart,
    sourceEnd,
    sourceDuration,
    trimStart: (item.trimStart ?? 0) / fps,
    speed: item.speed ?? 1,
    isReversed: item.isReversed === true,
    sourceOffsetAt,
  }
}

export const VideoClipVisualContent = memo(function VideoClipVisualContent({
  item,
  clipLeftFrames,
  clipWidthFrames,
  fps,
  preferImmediateRendering = false,
}: Omit<ClipContentProps, 'item'> & { item: MediaTimelineItem & { type: 'video' } }) {
  const showVideoFilmstrips = useSettingsStore(
    (s) => s.showFilmstrips && s.enableFilmstripExtraction,
  )
  const geometry = useMediaClipGeometry({
    clipLeftFrames,
    clipWidthFrames,
    fps,
    preferImmediateRendering,
    minVisualWidthPx: FILMSTRIP_MIN_WIDTH_PX,
  })
  const source = useMediaSourceTiming(item, fps)

  if (!geometry.showVisualContent || !showVideoFilmstrips) {
    return null
  }

  return (
    <div className="relative overflow-hidden flex-1 min-h-0">
      <Suspense fallback={null}>
        <LazyClipFilmstrip
          mediaId={item.mediaId}
          clipWidth={geometry.clipWidth}
          renderWidth={geometry.renderWidth}
          sourceStart={source.sourceStart}
          sourceEnd={source.sourceEnd}
          sourceDuration={source.sourceDuration}
          trimStart={source.trimStart}
          speed={source.speed}
          sourceOffsetAt={source.sourceOffsetAt}
          isReversed={source.isReversed}
          fps={fps}
          isVisible={geometry.clipVisibility.isVisible}
          visibleStartRatio={geometry.clipVisibility.visibleStartRatio}
          visibleEndRatio={geometry.clipVisibility.visibleEndRatio}
          pixelsPerSecond={geometry.pixelsPerSecond}
          preferImmediateRendering={preferImmediateRendering}
        />
      </Suspense>
    </div>
  )
})

export const AudioClipVisualContent = memo(function AudioClipVisualContent({
  item,
  clipLeftFrames,
  clipWidthFrames,
  fps,
  preferImmediateRendering = false,
  audioWaveformScale = 1,
}: Omit<ClipContentProps, 'item'> & { item: MediaTimelineItem & { type: 'audio' } }) {
  const showWaveforms = useSettingsStore((s) => s.showWaveforms)
  const geometry = useMediaClipGeometry({
    clipLeftFrames,
    clipWidthFrames,
    fps,
    preferImmediateRendering,
    minVisualWidthPx: WAVEFORM_MIN_WIDTH_PX,
  })
  const source = useMediaSourceTiming(item, fps)

  if (!geometry.showVisualContent || !showWaveforms) {
    return null
  }

  return (
    <div className="relative overflow-hidden bg-waveform-gradient flex-1 min-h-0">
      <div
        className="absolute inset-0"
        style={{
          transform: `scaleY(var(--timeline-audio-waveform-scale, ${audioWaveformScale}))`,
          transformOrigin: '50% 50%',
        }}
      >
        <Suspense fallback={null}>
          <LazyClipWaveform
            mediaId={item.mediaId}
            clipWidth={geometry.clipWidth}
            renderWidth={geometry.renderWidth}
            sourceStart={source.sourceStart}
            sourceEnd={source.sourceEnd}
            sourceDuration={source.sourceDuration}
            trimStart={source.trimStart}
            speed={source.speed}
            sourceOffsetAt={source.sourceOffsetAt}
            isReversed={source.isReversed}
            fps={fps}
            isVisible={geometry.clipVisibility.isVisible}
            visibleStartRatio={geometry.clipVisibility.visibleStartRatio}
            visibleEndRatio={geometry.clipVisibility.visibleEndRatio}
            pixelsPerSecond={geometry.pixelsPerSecond}
            liveTimelineZoom
          />
        </Suspense>
      </div>
    </div>
  )
})

export const ImageClipVisualContent = memo(function ImageClipVisualContent({
  item,
  clipLeftFrames,
  clipWidthFrames,
  fps,
  preferImmediateRendering = false,
}: Omit<ClipContentProps, 'item'> & { item: MediaTimelineItem & { type: 'image' } }) {
  const showFilmstrips = useSettingsStore((s) => s.showFilmstrips)
  const geometry = useMediaClipGeometry({
    clipLeftFrames,
    clipWidthFrames,
    fps,
    preferImmediateRendering,
    minVisualWidthPx: FILMSTRIP_MIN_WIDTH_PX,
  })
  const source = useMediaSourceTiming(item, fps)
  const mediaMimeType = useMediaLibraryStore.getState().mediaById[item.mediaId]?.mimeType
  const isAnimatedGif = mediaMimeType === 'image/gif' || isGifUrl(item.src)
  const isAnimatedWebp = mediaMimeType === 'image/webp' || isWebpUrl(item.src)

  if (!geometry.showVisualContent || !showFilmstrips) {
    return null
  }

  return (
    <div className="relative overflow-hidden flex-1 min-h-0">
      <Suspense fallback={null}>
        <LazyImageFilmstrip
          mediaId={item.mediaId}
          isAnimated={isAnimatedGif || isAnimatedWebp}
          animationFormat={isAnimatedWebp ? 'webp' : 'gif'}
          clipWidth={geometry.clipWidth}
          renderWidth={geometry.renderWidth}
          isVisible={geometry.clipVisibility.isVisible}
          src={item.src}
          sourceStart={source.sourceStart}
          sourceDuration={source.sourceDuration}
          trimStart={source.trimStart}
          speed={source.speed}
          fps={fps}
          visibleStartRatio={geometry.clipVisibility.visibleStartRatio}
          visibleEndRatio={geometry.clipVisibility.visibleEndRatio}
          pixelsPerSecond={geometry.pixelsPerSecond}
        />
      </Suspense>
    </div>
  )
})
