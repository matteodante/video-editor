import { memo, useEffect, useState, useMemo, useCallback, useRef } from 'react'
import { FilmstripSkeleton } from './filmstrip-skeleton'
import { computeFilmstripRenderWindow } from './render-window'
import { getFilmstripTileStride } from './filmstrip-canvas-geometry'
import { invalidateFilmstripImage } from './filmstrip-image-cache'
import { VisibleFilmstripCanvas } from './visible-filmstrip-canvas'
import { useFilmstrip, type FilmstripFrame } from '../../hooks/use-filmstrip'
import { resolveMediaUrl, resolveProxyUrl } from '@/features/timeline/deps/media-library-resolver'
import { useMediaBlobUrl } from '../../hooks/use-media-blob-url'
import { filmstripCache, THUMBNAIL_WIDTH } from '../../services/filmstrip-cache'
import { createLogger } from '@/shared/logging/logger'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { observeParentElementHeight } from '../measure-parent-height'
import { useTimelineViewportStore } from '../../stores/timeline-viewport-store'
import { CLIP_VISIBILITY_PREFETCH_MARGIN_PX } from '../../hooks/use-clip-visibility'
import { drawnSourceSeconds } from '@/studio/speed'

const logger = createLogger('ClipFilmstrip')

const VIEWPORT_PAD_TILES = 2
const VIEWPORT_PAD_PX = 600
const coverFrameIndexByMediaId = new Map<string, number>()

export function clearCoverFrameCache(mediaId?: string): void {
  if (mediaId !== undefined) {
    coverFrameIndexByMediaId.delete(mediaId)
    return
  }
  coverFrameIndexByMediaId.clear()
}

interface ClipFilmstripProps {
  mediaId: string
  clipWidth: number
  renderWidth?: number
  sourceStart: number
  sourceEnd?: number
  sourceDuration: number
  trimStart: number
  speed: number
  sourceOffsetAt?: (clipSeconds: number) => number
  isReversed?: boolean
  fps: number
  isVisible: boolean
  visibleStartRatio?: number
  visibleEndRatio?: number
  pixelsPerSecond: number
  preferImmediateRendering?: boolean
}

export const ClipFilmstrip = memo(function ClipFilmstrip({
  mediaId,
  clipWidth,
  renderWidth,
  sourceStart,
  sourceEnd,
  sourceDuration,
  trimStart,
  speed,
  sourceOffsetAt,
  isReversed = false,
  isVisible,
  visibleStartRatio = 0,
  visibleEndRatio = 1,
  pixelsPerSecond,
  preferImmediateRendering = false,
}: ClipFilmstripProps) {
  const containerRef = useRef<HTMLDivElement>(null)
  const [height, setHeight] = useState(0)
  const viewportWidth = useTimelineViewportStore((state) => state.viewportWidth)
  const { blobUrl, setBlobUrl, hasStartedLoadingRef, blobUrlVersion } = useMediaBlobUrl(mediaId)
  const refreshingFrameIndicesRef = useRef<Set<number>>(new Set())
  const proxyStatus = useMediaLibraryStore((s) => s.proxyStatus.get(mediaId) ?? null)

  const proxyBlobUrl = proxyStatus === 'ready' ? resolveProxyUrl(mediaId) : null
  const filmstripSourceUrl = proxyBlobUrl ?? blobUrl

  useEffect(() => {
    return observeParentElementHeight(containerRef.current, setHeight)
  }, [])

  const thumbnailWidth = Math.round(height * (16 / 9)) || THUMBNAIL_WIDTH

  const renderPixelsPerSecond = pixelsPerSecond
  const visibleClipWidth = clipWidth
  const renderClipWidth = Math.max(visibleClipWidth, renderWidth ?? visibleClipWidth)
  const effectiveStart = Math.max(0, sourceStart + trimStart)
  const effectiveEnd = Math.min(
    sourceDuration,
    Math.max(
      effectiveStart,
      sourceEnd ??
        drawnSourceSeconds({
          clipSeconds: visibleClipWidth / Math.max(1, renderPixelsPerSecond),
          effectiveStart,
          effectiveEnd: effectiveStart,
          speed,
          isReversed: false,
          sourceOffsetAt,
        }),
    ),
  )
  const initialPriorityWindowRef = useRef<{
    mediaId: string
    window: { startTime: number; endTime: number }
  } | null>(null)
  if (initialPriorityWindowRef.current?.mediaId !== mediaId) {
    initialPriorityWindowRef.current = null
  }
  if (isVisible && !initialPriorityWindowRef.current && effectiveEnd > effectiveStart) {
    initialPriorityWindowRef.current = {
      mediaId,
      window: {
        startTime: effectiveStart,
        endTime: Math.min(sourceDuration, Math.max(effectiveEnd, effectiveStart + 1)),
      },
    }
  }

  const priorityWindow =
    initialPriorityWindowRef.current?.mediaId === mediaId
      ? initialPriorityWindowRef.current.window
      : null
  const targetFrameCount = undefined
  const filmstripRenderWindow = useMemo(
    () =>
      computeFilmstripRenderWindow({
        renderWidth: renderClipWidth,
        visibleWidth: visibleClipWidth,
        tileWidth: thumbnailWidth,
        visibleStartRatio,
        visibleEndRatio,
        minimumPadTiles: VIEWPORT_PAD_TILES,
        minimumPadPx: VIEWPORT_PAD_PX,
        maxWindowWidth:
          viewportWidth > 0 ? viewportWidth + CLIP_VISIBILITY_PREFETCH_MARGIN_PX * 2 : undefined,
      }),
    [
      renderClipWidth,
      visibleClipWidth,
      thumbnailWidth,
      visibleStartRatio,
      visibleEndRatio,
      viewportWidth,
    ],
  )
  const targetFrameIndices = useMemo(() => {
    if (!isVisible || height <= 0 || renderPixelsPerSecond <= 0) return undefined
    if (effectiveEnd <= effectiveStart || sourceDuration <= 0) return undefined

    const pixelsPerSourceSecond = renderPixelsPerSecond / Math.max(0.0001, speed)
    const tileWidth = thumbnailWidth
    const { startTile, endTile } = filmstripRenderWindow
    if (endTile <= startTile) return undefined
    const tileStride = getFilmstripTileStride(startTile, endTile)

    const totalFrameCount = Math.max(1, Math.ceil(sourceDuration))
    const minInClipIndex =
      Math.ceil(effectiveStart) <= effectiveEnd
        ? Math.min(totalFrameCount - 1, Math.ceil(effectiveStart))
        : Math.max(0, Math.min(totalFrameCount - 1, Math.floor(effectiveStart)))
    const indices = new Set<number>()
    for (let slot = startTile; slot < endTile; slot += tileStride) {
      const slotCenterX = slot * tileWidth + tileWidth * tileStride * 0.5
      const slotCenterTime = isReversed
        ? effectiveEnd - slotCenterX / pixelsPerSourceSecond
        : drawnSourceSeconds({
            clipSeconds: slotCenterX / renderPixelsPerSecond,
            effectiveStart,
            effectiveEnd,
            speed,
            isReversed,
            sourceOffsetAt,
          })
      const floored = Math.max(0, Math.min(totalFrameCount - 1, Math.floor(slotCenterTime)))
      indices.add(floored < effectiveStart ? minInClipIndex : floored)
    }

    return indices.size > 0 ? Array.from(indices).sort((a, b) => a - b) : undefined
  }, [
    isVisible,
    height,
    renderPixelsPerSecond,
    effectiveEnd,
    effectiveStart,
    sourceDuration,
    speed,
    sourceOffsetAt,
    thumbnailWidth,
    filmstripRenderWindow,
    isReversed,
  ])

  useEffect(() => {
    if (!isVisible || !mediaId || proxyBlobUrl || hasStartedLoadingRef.current) {
      return
    }
    hasStartedLoadingRef.current = true

    let mounted = true
    const loadBlobUrl = async () => {
      try {
        const url = await resolveMediaUrl(mediaId)
        if (mounted && url) {
          setBlobUrl(url)
        }
      } catch (error) {
        logger.error('Failed to load media blob URL:', error)
      }
    }

    loadBlobUrl()

    return () => {
      mounted = false
    }
  }, [mediaId, isVisible, proxyBlobUrl, blobUrlVersion, hasStartedLoadingRef, setBlobUrl])

  const { frames, isLoading, error } = useFilmstrip({
    mediaId,
    blobUrl: filmstripSourceUrl,
    duration: sourceDuration,
    isVisible,
    enabled: sourceDuration > 0,
    priorityWindow,
    targetFrameCount,
    targetFrameIndices,
  })
  const [stableFrames, setStableFrames] = useState<FilmstripFrame[] | null>(null)

  useEffect(() => {
    setStableFrames(null)
  }, [mediaId])

  useEffect(() => {
    if (!frames || frames.length === 0) {
      if (!isLoading) {
        setStableFrames(null)
        coverFrameIndexByMediaId.delete(mediaId)
      }
      return
    }

    setStableFrames((current) => {
      if (isLoading && current && current.length > 0) {
        return current
      }
      return frames
    })
  }, [frames, isLoading, mediaId])

  const renderFrames = stableFrames ?? frames

  const handleFrameSourceError = useCallback(
    (frameIndex: number) => {
      if (!mediaId || refreshingFrameIndicesRef.current.has(frameIndex)) {
        return
      }

      const failedFrame = renderFrames?.find((frame) => frame.index === frameIndex)
      if (failedFrame?.url) {
        invalidateFilmstripImage(failedFrame.url)
      }

      refreshingFrameIndicesRef.current.add(frameIndex)
      void filmstripCache
        .refreshFrames(mediaId, [frameIndex])
        .catch((refreshError) => {
          logger.warn('Failed to refresh stale filmstrip frame URL:', refreshError)
        })
        .finally(() => {
          refreshingFrameIndicesRef.current.delete(frameIndex)
        })
    },
    [mediaId, renderFrames],
  )

  const coverFrame = useMemo(() => {
    if (!renderFrames || renderFrames.length === 0) return null
    const cachedIndex = coverFrameIndexByMediaId.get(mediaId)
    if (cachedIndex !== undefined) {
      const exact = renderFrames.find((frame) => frame.index === cachedIndex)
      if (exact) return exact
    }
    const fallback = renderFrames[Math.floor(renderFrames.length / 2)] ?? renderFrames[0] ?? null
    if (fallback) {
      coverFrameIndexByMediaId.set(mediaId, fallback.index)
    }
    return fallback
  }, [mediaId, renderFrames])
  if (error) {
    return null
  }

  if (!renderFrames || renderFrames.length === 0 || height === 0) {
    if (!isLoading && height > 0) {
      return <div ref={containerRef} className="absolute inset-0" />
    }
    return (
      <div ref={containerRef} className="absolute inset-0">
        <FilmstripSkeleton clipWidth={visibleClipWidth} height={height || 40} />
      </div>
    )
  }

  return (
    <div
      ref={containerRef}
      className="absolute inset-0"
      data-filmstrip-fallback
      style={{
        backgroundImage: coverFrame?.url ? `url(${coverFrame.url})` : undefined,
        backgroundRepeat: 'repeat-x',
        backgroundSize: `${thumbnailWidth}px ${height}px`,
      }}
    >
      <VisibleFilmstripCanvas
        renderWidth={renderClipWidth}
        height={height}
        visibleStartPx={filmstripRenderWindow.paddedStartX}
        visibleEndPx={filmstripRenderWindow.paddedEndX}
        frames={renderFrames}
        pixelsPerSecond={renderPixelsPerSecond}
        effectiveStart={effectiveStart}
        effectiveEnd={effectiveEnd}
        speed={speed}
        sourceOffsetAt={sourceOffsetAt}
        isReversed={isReversed}
        tileWidth={thumbnailWidth}
        coverFrame={coverFrame}
        onSourceError={handleFrameSourceError}
        liveTimelineViewport={!preferImmediateRendering && isVisible}
        liveViewportOverscanPx={CLIP_VISIBILITY_PREFETCH_MARGIN_PX}
      />
    </div>
  )
})
