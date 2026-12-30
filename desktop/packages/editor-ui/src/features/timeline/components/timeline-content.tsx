import { useMemo, useRef, useEffect, useLayoutEffect, useState, useCallback, memo } from 'react'
import { useTranslation } from 'react-i18next'

import { setScrollPosition } from '../stores/actions'
import { useItemsStore } from '../stores/items-store'
import { selectItemIds } from '../stores/items-store-indexes'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { registerZoomTo100, useZoomStore } from '../stores/zoom-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'

import {
  isMarqueeJustFinished,
  useMarqueeSelection,
} from '@/shared/marquee/use-marquee-selection'
import { useWaveformPrefetch } from '../hooks/use-waveform-prefetch'
import { useTimelineAudioSkimPreview } from '../hooks/use-timeline-audio-skim-preview'
import { withPerfMeasure, perfMarkRender } from '@/shared/logging/perf-marks'

import {
  SCROLL_SENSITIVITY,
  SCROLL_FRICTION,
  SCROLL_MIN_VELOCITY,
  MOMENTUM_REF_FRAME_MS,
  SCROLL_SMOOTHING,
  SCROLL_GESTURE_TIMEOUT,
  ZOOM_FRICTION,
  ZOOM_MAX,
  ZOOM_MIN,
  ZOOM_MIN_VELOCITY,
  TIMELINE_RULER_HEIGHT,
  TRACK_SECTION_DIVIDER_HEIGHT,
  computeWheelZoomStep,
} from '../constants'

import { TimelinePlayhead } from './timeline-playhead'
import { TimelinePreviewScrubber } from './timeline-preview-scrubber'
import { TimelineRulerSurface } from './timeline-ruler-surface'
import { TimelineTrack } from './timeline-track'
import { TimelineGuidelines } from './timeline-guidelines'
import { TimelineMediaDropZone } from './timeline-media-drop-zone'
import { TimelineRecordingOverlay } from './timeline-recording-overlay'
import { IO_LANE_HEIGHT } from './timeline-markers'
import { FirstTrackRowFrame, TrackRowFrame, TrackSectionDivider } from './track-row-frame'
import { MarqueeOverlay } from '@/shared/marquee/marquee-overlay'
import { announceTimelineMarqueeActive } from '../utils/timeline-interaction-events'
import { previewScrubberSuppressRef } from './preview-scrubber-suppress'

import { getVisibleTrackIds } from '../utils/group-utils'
import { getRazorSplitPosition } from '../utils/razor-snap'
import { getTrackKind } from '../utils/classic-tracks'
import { resizeTracksOfKindByDelta } from '../utils/track-resize'
import type { RazorSnapTarget } from '../utils/razor-snap'
import type { TimelineTrack as TimelineTrackType } from '@/types/timeline'
import { useMarkersStore } from '../stores/markers-store'
import { useTransitionsStore } from '../stores/transitions-store'
import { getFilteredItemSnapEdges } from '../utils/timeline-snap-utils'
import { getTimelineWidth, getZoomToFitLevel } from '../utils/timeline-layout'
import { DENSE_TIMELINE_TRACK_ITEM_THRESHOLD } from '../utils/timeline-dom-density'
import {
  getAnchoredZoomScrollLeft,
  getCursorZoomAnchor,
  getPlayheadZoomAnchor,
  type TimelineZoomAnchor,
} from '../utils/zoom-anchor'
import { frameToPixelsNow, pixelsToFrameNow } from '../utils/zoom-conversions'
import { applyTimelineLiveGeometry } from '../utils/timeline-live-geometry'
import {
  isTimelineMarqueeBackgroundTarget,
  resolveTimelineMarqueeItems,
  resolveTimelineMarqueeSelectionIds,
  shouldSuppressTimelineContainerClick,
} from '../utils/timeline-marquee-geometry'
import { setTimelineDensityMarqueePreview } from '../utils/timeline-density-marquee-preview'
import { notifyTimelineLiveScroll } from '@/shared/timeline/live-scroll-sync'
import { TimelineSettledContentZoomProvider } from './timeline-settled-content-zoom-provider'
import { getTimelineZoomInteractionShieldBounds } from '../utils/timeline-zoom-interaction-shield'

const ACTIVE_TIMELINE_GESTURE_CURSOR_CLASSES = [
  'timeline-cursor-trim-left', 'timeline-cursor-trim-right', 'timeline-cursor-ripple-left',
  'timeline-cursor-ripple-right', 'timeline-cursor-trim-center', 'timeline-cursor-slip-smart',
  'timeline-cursor-slide-smart', 'timeline-cursor-gauge', 'timeline-cursor-track-push',
] as const

const FINE_ZOOM_FACTOR = 1.1
const DENSE_TIMELINE_HOVER_PREVIEW_DELAY_MS = 150

type TrackScrollbarSection = 'video' | 'audio' | 'single'

function revealTrackInScrollContainer(container: HTMLDivElement | null, trackId: string): boolean {
  if (!container) {
    return false
  }

  const trackElement = Array.from(container.querySelectorAll<HTMLElement>('[data-track-id]')).find(
    (element) => element.getAttribute('data-track-id') === trackId,
  )

  if (!trackElement) {
    return false
  }

  const containerRect = container.getBoundingClientRect()
  const trackRect = trackElement.getBoundingClientRect()
  const trackTop = trackRect.top - containerRect.top + container.scrollTop
  const trackBottom = trackTop + trackRect.height
  const viewTop = container.scrollTop
  const viewBottom = viewTop + container.clientHeight

  if (trackTop < viewTop) {
    container.scrollTop = Math.max(0, trackTop)
  } else if (trackBottom > viewBottom) {
    container.scrollTop = Math.max(0, trackBottom - container.clientHeight)
  }

  return true
}

function useTrackSectionHasOverflow(
  scrollRef?: React.RefObject<HTMLDivElement | null>,
  hasTrackSections?: boolean,
  paneHeight?: number,
  trackCount?: number,
  primaryContentHeight?: number,
  secondaryContentHeight?: number,
) {
  const [hasOverflow, setHasOverflow] = useState(false)

  useLayoutEffect(() => {
    const element = scrollRef?.current
    if (!element) {
      setHasOverflow(false)
      return
    }
    let frame = 0
    const checkOverflow = () => {
      setHasOverflow(element.scrollHeight > element.clientHeight)
    }
    const scheduleCheck = () => {
      if (frame) return
      frame = window.requestAnimationFrame(() => { frame = 0; checkOverflow() })
    }
    checkOverflow()
    const resizeObserver = new ResizeObserver(scheduleCheck)
    resizeObserver.observe(element)
    const contentElement = element.firstElementChild
    if (contentElement instanceof HTMLElement) resizeObserver.observe(contentElement)
    return () => {
      if (frame) window.cancelAnimationFrame(frame)
      resizeObserver.disconnect()
    }
  }, [
    scrollRef,
    hasTrackSections,
    paneHeight,
    trackCount,
    primaryContentHeight,
    secondaryContentHeight,
  ])

  return hasOverflow
}

function TrackSectionScrollbarOverlay({
  section,
  height,
  scrollRef,
}: {
  section: TrackScrollbarSection
  height: number
  scrollRef?: React.RefObject<HTMLDivElement | null>
}) {
  const railRef = useRef<HTMLDivElement | null>(null)
  const thumbRef = useRef<HTMLDivElement | null>(null)
  const dragOffsetRef = useRef(0)
  const detachDragListenersRef = useRef<(() => void) | null>(null)
  const layoutRef = useRef({ railHeight: 0, thumbHeight: 0, maxThumbTravel: 0, overflowHeight: 0 })
  const railInset = 4

  const updateThumbLayout = useCallback(() => {
    const element = scrollRef?.current
    const thumb = thumbRef.current
    if (!element || !thumb) return

    const clientHeight = element.clientHeight
    const scrollHeight = element.scrollHeight
    const overflowHeight = scrollHeight - clientHeight
    const railHeight = Math.max(0, (railRef.current?.clientHeight ?? height) - railInset * 2)
    const thumbHeight =
      overflowHeight > 0
        ? Math.min(railHeight, Math.max(24, (clientHeight / scrollHeight) * railHeight))
        : 0
    const maxThumbTravel = Math.max(0, railHeight - thumbHeight)
    const scrollTop = element.scrollTop
    const thumbTop = overflowHeight > 0 ? (scrollTop / overflowHeight) * maxThumbTravel : 0

    layoutRef.current = { railHeight, thumbHeight, maxThumbTravel, overflowHeight }

    thumb.style.height = `${thumbHeight}px`
    thumb.style.top = `${railInset + thumbTop}px`
    thumb.style.display = thumbHeight > 0 ? '' : 'none'
  }, [height, scrollRef])

  const updateThumbPosition = useCallback(() => {
    const element = scrollRef?.current
    const thumb = thumbRef.current
    if (!element || !thumb) return

    const { maxThumbTravel, overflowHeight } = layoutRef.current
    if (overflowHeight <= 0 || maxThumbTravel <= 0) return

    const thumbTop = (element.scrollTop / overflowHeight) * maxThumbTravel
    thumb.style.top = `${railInset + thumbTop}px`
  }, [scrollRef])

  useEffect(() => {
    const element = scrollRef?.current
    if (!element) return
    let scrollFrameId = 0
    const scheduleThumbUpdate = () => {
      if (scrollFrameId !== 0) return
      scrollFrameId = window.requestAnimationFrame(() => {
        scrollFrameId = 0
        withPerfMeasure('tl.raf.scrollThumb', updateThumbPosition)
      })
    }
    const resizeObserver = new ResizeObserver(() => { updateThumbLayout() })
    resizeObserver.observe(element)
    const contentElement = element.firstElementChild
    if (contentElement instanceof HTMLElement) resizeObserver.observe(contentElement)
    element.addEventListener('scroll', scheduleThumbUpdate, { passive: true })
    updateThumbLayout()
    return () => {
      if (scrollFrameId !== 0) cancelAnimationFrame(scrollFrameId)
      element.removeEventListener('scroll', scheduleThumbUpdate)
      resizeObserver.disconnect()
    }
  }, [scrollRef, updateThumbLayout, updateThumbPosition])

  useEffect(() => {
    updateThumbLayout()
  }, [height, updateThumbLayout])

  const syncScrollFromClientY = useCallback(
    (clientY: number) => {
      const rail = railRef.current
      const scrollElement = scrollRef?.current
      const { maxThumbTravel, overflowHeight } = layoutRef.current
      if (!rail || !scrollElement || maxThumbTravel <= 0 || overflowHeight <= 0) return

      const railRect = rail.getBoundingClientRect()
      const nextThumbTop = Math.max(
        0,
        Math.min(maxThumbTravel, clientY - railRect.top - dragOffsetRef.current),
      )

      scrollElement.scrollTop = (nextThumbTop / maxThumbTravel) * overflowHeight
    },
    [scrollRef],
  )

  const stopDragging = useCallback(() => {
    if (detachDragListenersRef.current) {
      detachDragListenersRef.current()
      detachDragListenersRef.current = null
    }
    document.body.style.userSelect = ''
  }, [])

  useEffect(() => {
    return stopDragging
  }, [stopDragging])

  const handlePointerDown = useCallback(
    (event: React.PointerEvent<HTMLDivElement>) => {
      event.preventDefault()
      event.stopPropagation()

      const thumbRect = thumbRef.current?.getBoundingClientRect()
      const pointerStartedOnThumb =
        !!thumbRect && event.clientY >= thumbRect.top && event.clientY <= thumbRect.bottom

      dragOffsetRef.current =
        pointerStartedOnThumb && thumbRect
          ? event.clientY - thumbRect.top
          : layoutRef.current.thumbHeight / 2

      syncScrollFromClientY(event.clientY)

      const handlePointerMove = (moveEvent: PointerEvent) => {
        moveEvent.preventDefault()
        syncScrollFromClientY(moveEvent.clientY)
      }

      const handlePointerUp = () => {
        stopDragging()
      }

      document.body.style.userSelect = 'none'
      window.addEventListener('pointermove', handlePointerMove, { passive: false })
      window.addEventListener('pointerup', handlePointerUp, { passive: true })
      window.addEventListener('pointercancel', handlePointerUp, { passive: true })

      detachDragListenersRef.current = () => {
        window.removeEventListener('pointermove', handlePointerMove)
        window.removeEventListener('pointerup', handlePointerUp)
        window.removeEventListener('pointercancel', handlePointerUp)
      }
    },
    [stopDragging, syncScrollFromClientY],
  )

  if (height <= 0) {
    return null
  }

  return (
    <div
      className="relative shrink-0"
      style={{
        height:
          section === 'single'
            ? `${height}px`
            : `var(--timeline-${section}-pane-height, ${height}px)`,
      }}
      role="scrollbar"
      aria-label={`${section} track section scrollbar`}
      aria-controls="timeline-track-sections"
      aria-orientation="vertical"
      aria-valuemin={0}
      aria-valuemax={100}
      tabIndex={-1}
      onPointerDown={handlePointerDown}
    >
      <div ref={railRef} className="absolute inset-y-1 inset-x-0.5 rounded-sm bg-secondary/70">
        <div
          ref={thumbRef}
          className="absolute inset-x-0 rounded-sm bg-muted-foreground/55 hover:bg-muted-foreground/70 transition-colors cursor-grab active:cursor-grabbing active:bg-muted-foreground/75"
        />
      </div>
    </div>
  )
}

interface TimelineContentProps {
  duration: number
  tracks: TimelineTrackType[]
  scrollRef?: React.RefObject<HTMLDivElement | null>
  allTracksScrollRef?: React.RefObject<HTMLDivElement | null>
  videoTracksScrollRef?: React.RefObject<HTMLDivElement | null>
  audioTracksScrollRef?: React.RefObject<HTMLDivElement | null>
  videoPaneHeight?: number
  audioPaneHeight?: number
  onSectionDividerMouseDown?: (event: React.MouseEvent) => void
  onZoomHandlersReady?: (handlers: {
    handleZoomChange: (newZoom: number) => void
    handleZoomIn: () => void
    handleZoomOut: () => void
    handleZoomToFit: () => void
  }) => void
}

interface TimelineMarqueeLayerProps {
  containerRef: React.RefObject<HTMLDivElement | null>
  itemIds: string[]
  fps: number
  duration: number
  onSelectionChange: (ids: string[]) => void
  onMarqueeActiveChange: (active: boolean) => void
  onMarqueeGestureEnd: (event: MouseEvent, wasActualDrag: boolean) => void
  onMarqueeGestureCancel: () => void
}

const TimelineMarqueeLayer = memo(function TimelineMarqueeLayer({
  containerRef,
  itemIds,
  fps,
  duration,
  onSelectionChange,
  onMarqueeActiveChange,
  onMarqueeGestureEnd,
  onMarqueeGestureCancel,
}: TimelineMarqueeLayerProps) {
  const previewItemIdsRef = useRef<string[]>([])

  const setPreviewItemIds = useCallback(
    (ids: string[]) => {
      setTimelineDensityMarqueePreview(ids)
      const container = containerRef.current
      if (!container) {
        previewItemIdsRef.current = ids
        return
      }

      const nextIds = new Set(ids)
      for (const previousId of previewItemIdsRef.current) {
        if (nextIds.has(previousId)) {
          continue
        }
        container
          .querySelector(`[data-item-id="${previousId}"]`)
          ?.classList.remove('timeline-marquee-preview')
      }

      const previousIds = new Set(previewItemIdsRef.current)
      for (const id of ids) {
        if (previousIds.has(id)) {
          continue
        }
        container.querySelector(`[data-item-id="${id}"]`)?.classList.add('timeline-marquee-preview')
      }

      previewItemIdsRef.current = ids
    },
    [containerRef],
  )

  useEffect(() => {
    return () => {
      setPreviewItemIds([])
    }
  }, [setPreviewItemIds])

  const marqueeItems = useMemo(
    () =>
      itemIds.map((id) => ({
        id,
        getBoundingRect: () => {
          const element = containerRef.current?.querySelector(`[data-item-id="${id}"]`)
          if (!element) {
            return null
          }
          const rect = element.getBoundingClientRect()
          return {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            width: rect.width,
            height: rect.height,
          }
        },
      })),
    [containerRef, itemIds],
  )

  const resolveMarqueeItems = useCallback(() => {
    const container = containerRef.current
    if (!container) return []
    return resolveTimelineMarqueeItems(
      container,
      itemIds,
      useItemsStore.getState().itemById,
      duration * fps,
    )
  }, [containerRef, duration, fps, itemIds])

  const { marquee, isActive } = useMarqueeSelection({
    containerRef: containerRef as React.RefObject<HTMLElement>,
    items: marqueeItems,
    resolveItems: resolveMarqueeItems,
    onSelectionChange,
    onPreviewSelectionChange: setPreviewItemIds,
    onGestureEnd: onMarqueeGestureEnd,
    onGestureCancel: onMarqueeGestureCancel,
    enabled: itemIds.length > 0,
    threshold: 5,
    commitSelectionOnMouseUp: true,
  })

  useEffect(() => {
    onMarqueeActiveChange(isActive)
  }, [isActive, onMarqueeActiveChange])

  return <MarqueeOverlay marquee={marquee} />
})

interface TimelineTrackSectionsSurfaceProps {
  tracksContainerRef: React.RefObject<HTMLDivElement | null>
  fps: number
  actualDuration: number
  containerWidth: number
  initialTimelineWidth: number
  hasTrackSections: boolean
  videoTracks: TimelineTrackType[]
  audioTracks: TimelineTrackType[]
  singleSectionTracks: TimelineTrackType[]
  singleSectionKind: 'video' | 'audio'
  videoPaneHeight: number
  audioPaneHeight: number
  singleSectionHeight: number
  videoZoneHeight: number
  audioZoneHeight: number
  singleSectionZoneHeight: number
  topZoneAnchorTrackId: string | null
  bottomZoneAnchorTrackId: string | null
  singleSectionAnchorTrackId: string | null
  onSectionDividerMouseDown?: (event: React.MouseEvent) => void
  allTracksScrollRef?: React.RefObject<HTMLDivElement | null>
  videoTracksScrollRef?: React.RefObject<HTMLDivElement | null>
  audioTracksScrollRef?: React.RefObject<HTMLDivElement | null>
  children?: React.ReactNode
}

const TimelineTrackSectionsSurface = memo(function TimelineTrackSectionsSurface({
  tracksContainerRef,
  fps,
  actualDuration,
  containerWidth,
  initialTimelineWidth,
  hasTrackSections,
  videoTracks,
  audioTracks,
  singleSectionTracks,
  singleSectionKind,
  videoPaneHeight,
  audioPaneHeight,
  singleSectionHeight,
  videoZoneHeight,
  audioZoneHeight,
  singleSectionZoneHeight,
  topZoneAnchorTrackId,
  bottomZoneAnchorTrackId,
  singleSectionAnchorTrackId,
  onSectionDividerMouseDown,
  allTracksScrollRef,
  videoTracksScrollRef,
  audioTracksScrollRef,
  children,
}: TimelineTrackSectionsSurfaceProps) {
  const committedSurfaceRef = useRef<HTMLDivElement>(null)

  const applyTrackSurfaceZoom = useCallback(() => {
    const outer = tracksContainerRef.current
    const surface = committedSurfaceRef.current
    if (!outer || !surface) {
      return
    }

    const { pixelsPerSecond } = useZoomStore.getState()
    applyTimelineLiveGeometry({
      outer,
      surface,
      duration: actualDuration,
      viewportWidth: containerWidth,
      livePixelsPerSecond: pixelsPerSecond,
      fps,
    })
  }, [actualDuration, containerWidth, fps, tracksContainerRef])

  useLayoutEffect(() => {
    applyTrackSurfaceZoom()
  }, [applyTrackSurfaceZoom])

  useEffect(() => {
    return useZoomStore.subscribe((state, previousState) => {
      if (state.pixelsPerSecond === previousState.pixelsPerSecond) {
        return
      }
      applyTrackSurfaceZoom()
    })
  }, [applyTrackSurfaceZoom])

  const renderTrackSection = (
    sectionTracks: TimelineTrackType[],
    options: {
      section: 'video' | 'audio'
      height: number
      zoneHeight: number
      anchorTrackId: string | null
      firstTrackFrame: 'with-top-divider' | 'regular'
      scrollRef?: React.RefObject<HTMLDivElement | null>
    },
  ) => (
    <div
      ref={options.scrollRef}
      data-track-section-scroll={options.section}
      className="min-h-0 overflow-y-auto overflow-x-hidden"
      style={{
        height: `var(--timeline-${options.section}-pane-height, ${options.height}px)`,
      }}
    >
      <div className="relative min-h-full">
        {options.section === 'video' && options.anchorTrackId && (
          <TimelineMediaDropZone
            height={options.zoneHeight}
            zone="video"
            anchorTrackId={options.anchorTrackId}
          />
        )}
        {options.section === 'video' && !options.anchorTrackId && (
          <div
            aria-hidden="true"
            style={{
              height: `var(--timeline-video-zone-height, ${options.zoneHeight}px)`,
            }}
          />
        )}

        {sectionTracks.map((track, index) => {
          const RowFrame =
            options.firstTrackFrame === 'with-top-divider' && index === 0
              ? FirstTrackRowFrame
              : TrackRowFrame
          return (
            <RowFrame key={track.id}>
              <TimelineTrack track={track} />
            </RowFrame>
          )
        })}

        {options.section === 'audio' && options.anchorTrackId && (
          <TimelineMediaDropZone
            height={options.zoneHeight}
            zone="audio"
            anchorTrackId={options.anchorTrackId}
          />
        )}
        {options.section === 'audio' && !options.anchorTrackId && (
          <div
            aria-hidden="true"
            style={{
              height: `var(--timeline-audio-zone-height, ${options.zoneHeight}px)`,
            }}
          />
        )}
      </div>
    </div>
  )

  return (
    <div
      id="timeline-track-sections"
      ref={tracksContainerRef}
      className="relative timeline-tracks flex flex-1 min-h-0 flex-col"
      style={
        {
          width: `${initialTimelineWidth}px`,
          contain: 'layout style paint',
        } as React.CSSProperties
      }
    >
      <div
        ref={committedSurfaceRef}
        data-timeline-committed-surface="tracks"
        className="absolute inset-y-0 left-0 flex min-h-0 flex-col"
        style={
          {
            width: `${initialTimelineWidth}px`,
            contain: 'layout style paint',
            '--timeline-percent-per-frame':
              actualDuration > 0 && fps > 0 ? `${100 / (actualDuration * fps)}%` : '0%',
            '--timeline-percent-per-second': actualDuration > 0 ? `${100 / actualDuration}%` : '0%',
          } as React.CSSProperties
        }
      >
        {hasTrackSections ? (
          <>
            {renderTrackSection(videoTracks, {
              section: 'video',
              height: videoPaneHeight,
              zoneHeight: videoZoneHeight,
              anchorTrackId: topZoneAnchorTrackId,
              firstTrackFrame: 'with-top-divider',
              scrollRef: videoTracksScrollRef,
            })}
            <TrackSectionDivider onMouseDown={onSectionDividerMouseDown} />
            {renderTrackSection(audioTracks, {
              section: 'audio',
              height: audioPaneHeight,
              zoneHeight: audioZoneHeight,
              anchorTrackId: bottomZoneAnchorTrackId,
              firstTrackFrame: 'regular',
              scrollRef: audioTracksScrollRef,
            })}
          </>
        ) : (
          renderTrackSection(singleSectionTracks, {
            section: singleSectionKind,
            height: singleSectionHeight,
            zoneHeight: singleSectionZoneHeight,
            anchorTrackId: singleSectionAnchorTrackId,
            firstTrackFrame: 'with-top-divider',
            scrollRef: allTracksScrollRef,
          })
        )}
      </div>
      {children}
    </div>
  )
})

export const TimelineContent = memo(function TimelineContent({
  duration,
  tracks,
  scrollRef,
  allTracksScrollRef,
  videoTracksScrollRef,
  audioTracksScrollRef,
  videoPaneHeight = 0,
  audioPaneHeight = 0,
  onSectionDividerMouseDown,
  onZoomHandlersReady,
}: TimelineContentProps) {
  void duration

  perfMarkRender('TimelineContent')
  const { t } = useTranslation()

  useWaveformPrefetch()

  const fps = useTimelineSettingsStore((s) => s.fps)

  const videoTracks = useMemo(
    () => tracks.filter((track) => getTrackKind(track) === 'video'),
    [tracks],
  )
  const audioTracks = useMemo(
    () => tracks.filter((track) => getTrackKind(track) === 'audio'),
    [tracks],
  )
  const hasTrackSections = videoTracks.length > 0 && audioTracks.length > 0
  const firstTrackId = tracks[0]?.id ?? null
  const lastTrackId = tracks[tracks.length - 1]?.id ?? null
  const topZoneAnchorTrackId =
    tracks.find((track) => getTrackKind(track) === 'video')?.id ?? firstTrackId
  const bottomZoneAnchorTrackId =
    [...tracks].reverse().find((track) => getTrackKind(track) === 'audio')?.id ?? lastTrackId
  const videoSectionContentHeight = useMemo(
    () => videoTracks.reduce((sum, track) => sum + track.height, 0),
    [videoTracks],
  )
  const audioSectionContentHeight = useMemo(
    () => audioTracks.reduce((sum, track) => sum + track.height, 0),
    [audioTracks],
  )
  const videoZoneHeight = useMemo(
    () => Math.max(24, videoPaneHeight - videoSectionContentHeight),
    [videoPaneHeight, videoSectionContentHeight],
  )
  const audioZoneHeight = useMemo(
    () => Math.max(24, audioPaneHeight - audioSectionContentHeight),
    [audioPaneHeight, audioSectionContentHeight],
  )

  const furthestItemEndFrame = useItemsStore((s) => s.maxItemEndFrame)
  const maxTimelineFrame = Math.floor(Math.max(furthestItemEndFrame / fps, 10) * fps)
  const selectItems = useSelectionStore((s) => s.selectItems)
  const selectMarker = useSelectionStore((s) => s.selectMarker)
  const clearItemSelection = useSelectionStore((s) => s.clearItemSelection)
  const activeTrackId = useSelectionStore((s) => s.activeTrackId)
  const isTranscriptionDialogOpen = useEditorStore((s) => s.transcriptionDialogDepth > 0)
  const isDragging = useSelectionStore((s) => !!s.dragState?.isDragging)
  const containerRef = useRef<HTMLDivElement>(null)
  const zoomInteractionShieldRef = useRef<HTMLDivElement>(null)
  const rulerCoordinateSurfaceRef = useRef<HTMLDivElement>(null)
  const tracksContainerRef = useRef<HTMLDivElement>(null)
  const [containerWidth, setContainerWidth] = useState(0)
  const marqueeWasActiveRef = useRef(false)
  const marqueeActiveRef = useRef(false)
  const marqueeShiftHeldRef = useRef(false)
  const marqueeInitialSelectedIdsRef = useRef<string[]>([])
  const marqueeAppendOnCommitRef = useRef(false)
  const pointerDownOnItemRef = useRef(false)
  const marqueeResetTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const marqueePointerDownRef = useRef(false)
  const marqueeReleasePreviewRef = useRef<{ frame: number; itemId?: string } | null>(null)
  const marqueeReleaseRafRef = useRef<number | null>(null)
  const dragWasActiveRef = useRef(false)
  const scrubWasActiveRef = useRef(false)
  const scrubTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const verticalScrollTargetRef = useRef<HTMLDivElement | null>(null)

  const setPreviewFrame = usePlaybackStore((s) => s.setPreviewFrame)
  const setPreviewFrameRef = useRef(setPreviewFrame)
  setPreviewFrameRef.current = setPreviewFrame
  const previewRafRef = useRef<number | null>(null)
  const previewDelayTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const cancelPendingHoverPreview = useCallback(() => {
    if (previewDelayTimeoutRef.current !== null) {
      clearTimeout(previewDelayTimeoutRef.current)
      previewDelayTimeoutRef.current = null
    }
    if (previewRafRef.current !== null) {
      cancelAnimationFrame(previewRafRef.current)
      previewRafRef.current = null
    }
  }, [])
  useTimelineAudioSkimPreview()

  const pixelsToFrameRef = useRef(pixelsToFrameNow)
  const maxTimelineFrameRef = useRef(maxTimelineFrame)
  maxTimelineFrameRef.current = maxTimelineFrame

  useEffect(() => {
    return usePlaybackStore.subscribe((state, prev) => {
      if (state.isPlaying && !prev.isPlaying) {
        state.setPreviewFrame(null)
      }
    })
  }, [])

  useEffect(() => {
    if (!isDragging) return
    cancelPendingHoverPreview()
    if (usePlaybackStore.getState().previewFrame !== null) {
      usePlaybackStore.getState().setPreviewFrame(null)
    }
  }, [cancelPendingHoverPreview, isDragging])

  useEffect(() => {
    if (!isTranscriptionDialogOpen) return
    if (usePlaybackStore.getState().previewFrame !== null) {
      usePlaybackStore.getState().setPreviewFrame(null)
    }
  }, [isTranscriptionDialogOpen])

  useEffect(() => {
    return () => {
      cancelPendingHoverPreview()
    }
  }, [cancelPendingHoverPreview])

  const currentFrameRef = useRef(usePlaybackStore.getState().currentFrame)
  useEffect(() => {
    return usePlaybackStore.subscribe((state) => {
      currentFrameRef.current = state.currentFrame
    })
  }, [])

  const frameToPixelsRef = useRef(frameToPixelsNow)

  const actualDurationRef = useRef(10)

  const velocityXRef = useRef(0)
  const velocityYRef = useRef(0)
  const velocityZoomRef = useRef(0)
  const momentumIdRef = useRef<number | null>(null)
  const momentumLastTimeRef = useRef(0)
  const lastWheelTimeRef = useRef(0)
  const zoomCursorXRef = useRef(0)
  const pendingScrollRef = useRef<number | null>(null)
  const lastZoomApplyTimeRef = useRef(0)
  const ZOOM_UPDATE_INTERVAL = 50
  const viewportSyncRafRef = useRef<number | null>(null)
  const queuedZoomLevelRef = useRef<number | null>(null)
  const queuedZoomScrollLeftRef = useRef<number | null>(null)
  const zoomApplyRafRef = useRef<number | null>(null)
  const scrollLeftRef = useRef(0)
  const timelineWidthRef = useRef(0)

  const viewportDimsRef = useRef<{
    width: number
    height: number
    left: number
    top: number
    fullHeight: number
  } | null>(null)

  const syncViewportFromContainer = useCallback((knownScrollLeft?: number, immediate = false) => {
    const container = containerRef.current
    if (!container) return
    const dims = viewportDimsRef.current
    const viewportWidth = dims?.width ?? container.clientWidth
    const viewportHeight =
      dims?.height ?? tracksContainerRef.current?.clientHeight ?? container.clientHeight
    const scrollLeft = knownScrollLeft ?? container.scrollLeft
    const scrollTop = knownScrollLeft !== undefined ? 0 : container.scrollTop
    const viewport = {
      scrollLeft,
      scrollTop,
      viewportWidth,
      viewportHeight,
    }
    const viewportStore = useTimelineViewportStore.getState()
    if (immediate) {
      viewportStore.setViewportImmediate(viewport)
    } else {
      viewportStore.setViewport(viewport)
    }
  }, [])

  const scheduleViewportSync = useCallback(() => {
    if (viewportSyncRafRef.current !== null) return
    viewportSyncRafRef.current = requestAnimationFrame(() => {
      viewportSyncRafRef.current = null
      withPerfMeasure('tl.raf.viewportSync', () => syncViewportFromContainer(scrollLeftRef.current))
    })
  }, [syncViewportFromContainer])

  const mergedRef = useCallback(
    (node: HTMLDivElement | null) => {
      containerRef.current = node
      if (scrollRef) {
        ;(scrollRef as React.MutableRefObject<HTMLDivElement | null>).current = node
      }
      if (node) {
        const tracksViewportHeight = tracksContainerRef.current?.clientHeight ?? node.clientHeight
        useTimelineViewportStore.getState().setViewport({
          scrollLeft: node.scrollLeft,
          scrollTop: node.scrollTop,
          viewportWidth: node.clientWidth,
          viewportHeight: tracksViewportHeight,
        })
      }
    },
    [scrollRef],
  )

  useEffect(() => {
    const updateWidth = () => {
      const container = containerRef.current
      if (!container) return
      const containerRect = container.getBoundingClientRect()
      viewportDimsRef.current = {
        width: container.clientWidth,
        height: tracksContainerRef.current?.clientHeight ?? container.clientHeight,
        left: containerRect.left,
        top: containerRect.top,
        fullHeight: containerRect.height,
      }
      setContainerWidth(container.clientWidth)
      syncViewportFromContainer()
    }

    updateWidth()

    const idleId = requestIdleCallback(updateWidth)

    window.addEventListener('resize', updateWidth)
    const observedContainer = containerRef.current
    const observedTracks = tracksContainerRef.current
    let lastTracksHeight = observedTracks?.clientHeight ?? 0
    let widthRaf = 0
    const scheduleUpdateWidth = () => {
      if (widthRaf) return
      widthRaf = window.requestAnimationFrame(() => { widthRaf = 0; updateWidth() })
    }
    const ro = new ResizeObserver((entries) => {
      const shouldMeasure = entries.some((entry) => {
        if (entry.target === observedContainer) return true
        if (entry.target !== observedTracks) return false
        const nextHeight = entry.contentRect.height
        if (Math.abs(nextHeight - lastTracksHeight) < 0.5) return false
        lastTracksHeight = nextHeight
        return true
      })
      if (shouldMeasure) scheduleUpdateWidth()
    })
    if (observedContainer) ro.observe(observedContainer)
    if (observedTracks) ro.observe(observedTracks)

    return () => {
      if (widthRaf) window.cancelAnimationFrame(widthRaf)
      cancelIdleCallback(idleId)
      if (viewportSyncRafRef.current !== null) {
        cancelAnimationFrame(viewportSyncRafRef.current)
        viewportSyncRafRef.current = null
      }
      window.removeEventListener('resize', updateWidth)
      ro.disconnect()
    }
  }, [syncViewportFromContainer])

  useEffect(() => {
    if (containerRef.current) {
      const width = containerRef.current.clientWidth
      if (width > 0 && width !== containerWidth) {
        setContainerWidth(width)
      }
      syncViewportFromContainer()
    }
  }, [furthestItemEndFrame, containerWidth, syncViewportFromContainer])

  const scrollUpdateTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const SCROLL_PERSIST_DEBOUNCE_MS = 150

  useEffect(() => {
    const container = containerRef.current
    if (!container) return

    const handleScroll = () => {
      scrollLeftRef.current = container.scrollLeft
      scheduleViewportSync()

      if (scrollUpdateTimeoutRef.current !== null) {
        clearTimeout(scrollUpdateTimeoutRef.current)
      }
      scrollUpdateTimeoutRef.current = setTimeout(() => {
        scrollUpdateTimeoutRef.current = null
        setScrollPosition(scrollLeftRef.current)
      }, SCROLL_PERSIST_DEBOUNCE_MS)
    }

    container.addEventListener('scroll', handleScroll, { passive: true })

    return () => {
      container.removeEventListener('scroll', handleScroll)
      if (scrollUpdateTimeoutRef.current !== null) {
        clearTimeout(scrollUpdateTimeoutRef.current)
      }
      if (viewportSyncRafRef.current !== null) {
        cancelAnimationFrame(viewportSyncRafRef.current)
        viewportSyncRafRef.current = null
      }
    }
  }, [scheduleViewportSync])

  const initialScrollRestored = useRef(false)
  useEffect(() => {
    if (initialScrollRestored.current) return
    const container = containerRef.current
    if (!container) return

    const savedScrollPosition = useTimelineSettingsStore.getState().scrollPosition
    if (savedScrollPosition > 0) {
      container.scrollLeft = savedScrollPosition
      scrollLeftRef.current = savedScrollPosition
    }
    syncViewportFromContainer()
    initialScrollRestored.current = true
  }, [syncViewportFromContainer])

  useLayoutEffect(() => {
    const container = containerRef.current
    if (pendingScrollRef.current !== null && container) {
      const next = pendingScrollRef.current
      container.scrollLeft = next
      pendingScrollRef.current = null
      scrollLeftRef.current = next
      syncViewportFromContainer(next)
    }
  })

  const pendingScrollToFrame = useTimelineViewportStore((s) => s.pendingScrollToFrame)
  useEffect(() => {
    if (pendingScrollToFrame === null) return
    const container = containerRef.current
    if (!container) return
    useTimelineViewportStore.getState().clearScrollToFrame()

    const frameX = frameToPixelsRef.current(pendingScrollToFrame)
    const sl = container.scrollLeft
    const vw = container.clientWidth
    if (frameX >= sl && frameX <= sl + vw) return

    container.scrollLeft = Math.max(0, frameX - vw / 2)
    syncViewportFromContainer()
  }, [pendingScrollToFrame, syncViewportFromContainer])

  useLayoutEffect(() => {
    if (!activeTrackId) {
      return
    }

    const scrollContainers = [
      videoTracksScrollRef?.current ?? null,
      audioTracksScrollRef?.current ?? null,
      allTracksScrollRef?.current ?? null,
    ]

    for (const container of scrollContainers) {
      if (revealTrackInScrollContainer(container, activeTrackId)) {
        break
      }
    }
  }, [
    activeTrackId,
    videoTracks.length,
    audioTracks.length,
    tracks.length,
    videoTracksScrollRef,
    audioTracksScrollRef,
    allTracksScrollRef,
  ])

  const itemIds = useItemsStore(selectItemIds)

  const handleMarqueeSelectionChange = useCallback(
    (ids: string[]) => {
      const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
      const append = marqueeAppendOnCommitRef.current
      const previousSelectedIds = marqueeInitialSelectedIdsRef.current
      marqueeAppendOnCommitRef.current = false
      marqueeInitialSelectedIdsRef.current = []

      selectItems(
        resolveTimelineMarqueeSelectionIds({
          previousSelectedIds,
          intersectedIds: ids,
          append,
          items: useItemsStore.getState().items,
          linkedSelectionEnabled,
        }),
      )
    },
    [selectItems],
  )

  const scheduleMarqueeActiveReset = useCallback(() => {
    if (marqueeResetTimeoutRef.current !== null) {
      clearTimeout(marqueeResetTimeoutRef.current)
    }
    marqueeResetTimeoutRef.current = setTimeout(() => {
      marqueeWasActiveRef.current = false
      marqueeResetTimeoutRef.current = null
    }, 150)
  }, [])

  const handleMarqueeActiveChange = useCallback(
    (active: boolean) => {
      announceTimelineMarqueeActive(active)
      marqueeActiveRef.current = active
      if (marqueeResetTimeoutRef.current !== null) {
        clearTimeout(marqueeResetTimeoutRef.current)
        marqueeResetTimeoutRef.current = null
      }

      if (active) {
        previewScrubberSuppressRef.current = true
        cancelPendingHoverPreview()
        if (!marqueeShiftHeldRef.current) {
          clearItemSelection()
        }
        marqueeWasActiveRef.current = true
        setPreviewFrameRef.current(null)
        return
      }

      previewScrubberSuppressRef.current = false
      if (!marqueeWasActiveRef.current) {
        return
      }

      scheduleMarqueeActiveReset()
    },
    [cancelPendingHoverPreview, clearItemSelection, scheduleMarqueeActiveReset],
  )

  useEffect(() => {
    return () => {
      previewScrubberSuppressRef.current = false
      if (marqueeResetTimeoutRef.current !== null) {
        clearTimeout(marqueeResetTimeoutRef.current)
      }
    }
  }, [])

  useEffect(() => {
    if (isDragging) {
      dragWasActiveRef.current = true
    } else if (dragWasActiveRef.current) {
      const timeout = setTimeout(() => {
        dragWasActiveRef.current = false
      }, 100)
      return () => clearTimeout(timeout)
    }
  }, [isDragging])

  useEffect(() => {
    const handleScrubStart = (e: MouseEvent) => {
      const target = e.target as HTMLElement
      if (target.closest('[data-playhead-handle]') || target.closest('.timeline-ruler')) {
        scrubWasActiveRef.current = true
      }
    }

    const handleScrubEnd = () => {
      if (scrubWasActiveRef.current) {
        if (scrubTimeoutRef.current !== null) {
          clearTimeout(scrubTimeoutRef.current)
          scrubTimeoutRef.current = null
        }

        scrubTimeoutRef.current = setTimeout(() => {
          scrubWasActiveRef.current = false
          scrubTimeoutRef.current = null
        }, 100)
      }
    }

    document.addEventListener('mousedown', handleScrubStart, true)
    document.addEventListener('mouseup', handleScrubEnd)

    return () => {
      document.removeEventListener('mousedown', handleScrubStart, true)
      document.removeEventListener('mouseup', handleScrubEnd)
      if (scrubTimeoutRef.current !== null) {
        clearTimeout(scrubTimeoutRef.current)
        scrubTimeoutRef.current = null
      }
    }
  }, [])

  const handleContainerClick = (e: React.MouseEvent) => {
    const pointerDownOnItem = pointerDownOnItemRef.current
    pointerDownOnItemRef.current = false

    if (
      shouldSuppressTimelineContainerClick({
        marqueeWasActive: marqueeWasActiveRef.current,
        marqueeJustFinished: isMarqueeJustFinished(),
        dragWasActive: dragWasActiveRef.current,
        scrubWasActive: scrubWasActiveRef.current,
        pointerDownOnItem,
        shiftKey: e.shiftKey,
        metaKey: e.metaKey,
        ctrlKey: e.ctrlKey,
      })
    ) {
      return
    }

    const target = e.target as HTMLElement
    if (target.closest('[role="menu"]')) {
      return
    }

    const clickedOnItem = target.closest('[data-item-id]')

    if (!clickedOnItem) {
      clearItemSelection()
      selectMarker(null)
    }
  }

  const buildRazorSnapTargets = useCallback((): RazorSnapTarget[] => {
    const items = useItemsStore.getState().items
    const tracks = useItemsStore.getState().tracks
    const transitions = useTransitionsStore.getState().transitions
    const visibleTrackIds = getVisibleTrackIds(tracks)

    const targets: RazorSnapTarget[] = getFilteredItemSnapEdges(items, transitions, visibleTrackIds)

    targets.push({ frame: Math.round(currentFrameRef.current), type: 'playhead' })

    const markers = useMarkersStore.getState().markers
    for (const marker of markers) {
      targets.push({ frame: marker.frame, type: 'marker' })
    }

    return targets
  }, [])

  const handleTimelineMouseDownCapture = useCallback(
    (e: React.MouseEvent) => {
      if (e.button !== 0) return

      const target = e.target as HTMLElement
      pointerDownOnItemRef.current = Boolean(
        target.closest('[data-item-id]') || target.closest('[data-timeline-density-bucket]'),
      )

      if (!isTimelineMarqueeBackgroundTarget(target)) {
        return
      }

      marqueePointerDownRef.current = true
      marqueeShiftHeldRef.current = e.shiftKey
      marqueeInitialSelectedIdsRef.current = [...useSelectionStore.getState().selectedItemIds]
      marqueeAppendOnCommitRef.current = false
      if (marqueeReleaseRafRef.current !== null) {
        cancelAnimationFrame(marqueeReleaseRafRef.current)
        marqueeReleaseRafRef.current = null
      }
      const playback = usePlaybackStore.getState()
      marqueeReleasePreviewRef.current =
        playback.previewFrame === null
          ? null
          : { frame: playback.previewFrame, itemId: playback.previewItemId ?? undefined }
      cancelPendingHoverPreview()
    },
    [cancelPendingHoverPreview],
  )

  const finishMarqueePointerGesture = useCallback(
    (e: MouseEvent, wasActualDrag: boolean) => {
      const wasMarqueePointerGesture = marqueePointerDownRef.current
      const releasePreview = marqueeReleasePreviewRef.current
      marqueeAppendOnCommitRef.current =
        wasActualDrag && (marqueeShiftHeldRef.current || e.shiftKey)
      marqueeShiftHeldRef.current = false
      marqueePointerDownRef.current = false
      marqueeActiveRef.current = false
      previewScrubberSuppressRef.current = false
      marqueeReleasePreviewRef.current = null

      if (wasActualDrag) {
        marqueeWasActiveRef.current = true
        scheduleMarqueeActiveReset()
      } else {
        marqueeInitialSelectedIdsRef.current = []
      }

      if (!wasMarqueePointerGesture) return

      if (wasActualDrag) {
        setPreviewFrameRef.current(null)
        return
      }

      const container = containerRef.current
      const rect = container?.getBoundingClientRect()
      const pointerIsInsideTimeline =
        rect !== undefined &&
        e.clientX >= rect.left &&
        e.clientX <= rect.right &&
        e.clientY >= rect.top &&
        e.clientY <= rect.bottom

      if (pointerIsInsideTimeline && releasePreview) {
        marqueeReleaseRafRef.current = requestAnimationFrame(() => {
          marqueeReleaseRafRef.current = null
          setPreviewFrameRef.current(releasePreview.frame, releasePreview.itemId)
        })
      } else {
        setPreviewFrameRef.current(null)
      }
    },
    [scheduleMarqueeActiveReset],
  )

  const cancelMarqueePointerGesture = useCallback(() => {
    const wasMarqueePointerGesture = marqueePointerDownRef.current
    marqueePointerDownRef.current = false
    marqueeActiveRef.current = false
    marqueeShiftHeldRef.current = false
    marqueeInitialSelectedIdsRef.current = []
    marqueeAppendOnCommitRef.current = false
    previewScrubberSuppressRef.current = false
    marqueeReleasePreviewRef.current = null

    if (!wasMarqueePointerGesture) return
    if (marqueeReleaseRafRef.current !== null) {
      cancelAnimationFrame(marqueeReleaseRafRef.current)
      marqueeReleaseRafRef.current = null
    }
    setPreviewFrameRef.current(null)
  }, [])

  useEffect(
    () => () => {
      if (marqueeReleaseRafRef.current !== null) {
        cancelAnimationFrame(marqueeReleaseRafRef.current)
      }
    },
    [],
  )

  const handleTimelineMouseMove = useCallback(
    (e: React.MouseEvent) => {
      if (useZoomStore.getState().isZoomInteracting) {
        cancelPendingHoverPreview()
        return
      }

      // React also sends here the moves over a clip's menu, which is drawn outside the timeline.
      if (useEditorStore.getState().transcriptionDialogDepth > 0 || !e.currentTarget.contains(e.target as Node)) {
        cancelPendingHoverPreview()
        if (usePlaybackStore.getState().previewFrame !== null) {
          setPreviewFrameRef.current(null)
        }
        return
      }

      if (usePlaybackStore.getState().isPlaying) {
        cancelPendingHoverPreview()
        if (usePlaybackStore.getState().previewFrame !== null) {
          setPreviewFrameRef.current(null)
        }
        return
      }

      const body = document.body
      const gestureCursorActive = ACTIVE_TIMELINE_GESTURE_CURSOR_CLASSES.some((className) =>
        body.classList.contains(className),
      )
      const interactionLockActive = gestureCursorActive || body.style.userSelect === 'none'
      if (interactionLockActive && !marqueePointerDownRef.current) {
        cancelPendingHoverPreview()
        if (usePlaybackStore.getState().previewFrame !== null) {
          setPreviewFrameRef.current(null)
        }
        return
      }

      if (
        !marqueePointerDownRef.current &&
        (dragWasActiveRef.current || scrubWasActiveRef.current)
      ) {
        cancelPendingHoverPreview()
        return
      }

      const scrollContainer = containerRef.current
      if (!scrollContainer) return

      const containerLeft =
        viewportDimsRef.current?.left ?? scrollContainer.getBoundingClientRect().left
      const x = e.clientX - containerLeft + scrollContainer.scrollLeft

      const isRazor = useSelectionStore.getState().activeTool === 'razor'
      let frame: number
      if (isRazor && e.shiftKey) {
        const snapTargets = buildRazorSnapTargets()
        const { splitFrame } = getRazorSplitPosition({
          cursorX: x,
          currentFrame: currentFrameRef.current,
          isPlaying: false,
          frameToPixels: frameToPixelsRef.current,
          pixelsToFrame: pixelsToFrameRef.current,
          shiftHeld: true,
          snapTargets,
        })
        frame = Math.max(0, Math.min(splitFrame, maxTimelineFrameRef.current))
      } else {
        frame = Math.max(
          0,
          Math.min(Math.round(pixelsToFrameRef.current(x)), maxTimelineFrameRef.current),
        )
      }

      const target = e.target as HTMLElement
      const itemEl = target.closest('[data-item-id]') as HTMLElement | null
      const itemId = itemEl?.dataset.itemId

      if (marqueePointerDownRef.current || marqueeActiveRef.current) {
        cancelPendingHoverPreview()
        return
      }

      cancelPendingHoverPreview()
      const schedulePreviewFrame = () => {
        previewDelayTimeoutRef.current = null
        previewRafRef.current = requestAnimationFrame(() => {
          previewRafRef.current = null
          withPerfMeasure('tl.raf.previewHover', () => setPreviewFrameRef.current(frame, itemId))
        })
      }
      if (
        useItemsStore.getState().items.length >= DENSE_TIMELINE_TRACK_ITEM_THRESHOLD &&
        usePlaybackStore.getState().previewFrame === null
      ) {
        previewDelayTimeoutRef.current = setTimeout(
          schedulePreviewFrame,
          DENSE_TIMELINE_HOVER_PREVIEW_DELAY_MS,
        )
      } else {
        schedulePreviewFrame()
      }
    },
    [buildRazorSnapTargets, cancelPendingHoverPreview],
  )

  const handleTimelineMouseLeave = useCallback(() => {
    if (marqueePointerDownRef.current) return

    cancelPendingHoverPreview()
    setPreviewFrameRef.current(null)
  }, [cancelPendingHoverPreview])

  const { actualDuration, timelineWidth } = useMemo(() => {
    const furthestItemEnd = furthestItemEndFrame / fps

    const contentDuration = Math.max(furthestItemEnd, 10)

    const effectiveContainerWidth = containerWidth > 0 ? containerWidth : 1920
    const settledContentWidth = contentDuration * useZoomStore.getState().contentPixelsPerSecond

    return {
      actualDuration: contentDuration,
      timelineWidth: getTimelineWidth({
        contentWidth: settledContentWidth,
        viewportWidth: effectiveContainerWidth,
      }),
    }
  }, [furthestItemEndFrame, fps, containerWidth])

  actualDurationRef.current = actualDuration
  timelineWidthRef.current = timelineWidth

  useLayoutEffect(() => {
    const container = containerRef.current
    if (!container) {
      return
    }

    const cachedWidth = viewportDimsRef.current?.width
    const viewportWidthForClamp = cachedWidth ?? container.clientWidth
    const maxScrollLeft = Math.max(0, timelineWidth - viewportWidthForClamp)
    const currentScrollLeft =
      cachedWidth !== undefined ? scrollLeftRef.current : container.scrollLeft
    if (currentScrollLeft <= maxScrollLeft + 1) {
      return
    }

    container.scrollLeft = maxScrollLeft
    scrollLeftRef.current = maxScrollLeft
    syncViewportFromContainer(maxScrollLeft)
  }, [timelineWidth, syncViewportFromContainer])

  const scheduleZoomApply = useCallback(
    (nextZoomLevel: number, nextScrollLeft: number) => {
      queuedZoomLevelRef.current = nextZoomLevel
      queuedZoomScrollLeftRef.current = nextScrollLeft

      if (zoomApplyRafRef.current !== null) {
        return
      }

      zoomApplyRafRef.current = requestAnimationFrame(() => {
        zoomApplyRafRef.current = null
        withPerfMeasure('tl.raf.zoomApply', () => {
          const queuedZoomLevel = queuedZoomLevelRef.current
          const queuedScrollLeft = queuedZoomScrollLeftRef.current
          queuedZoomLevelRef.current = null
          queuedZoomScrollLeftRef.current = null

          if (queuedZoomLevel === null || queuedScrollLeft === null) {
            return
          }

          useZoomStore.getState().setZoomLevelImmediate(queuedZoomLevel)
          const container = containerRef.current
          if (container) {
            container.scrollLeft = queuedScrollLeft
            scrollLeftRef.current = queuedScrollLeft
            syncViewportFromContainer(queuedScrollLeft, true)
            notifyTimelineLiveScroll(container)
          }
        })
      })
    },
    [syncViewportFromContainer],
  )

  const clearQueuedZoomApply = useCallback(() => {
    queuedZoomLevelRef.current = null
    queuedZoomScrollLeftRef.current = null
    if (zoomApplyRafRef.current !== null) {
      cancelAnimationFrame(zoomApplyRafRef.current)
      zoomApplyRafRef.current = null
    }
  }, [])

  const applyZoomWithAnchor = useCallback(
    (newZoomLevel: number, anchor: TimelineZoomAnchor) => {
      const currentZoom = queuedZoomLevelRef.current ?? useZoomStore.getState().level
      const clampedZoom = Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, newZoomLevel))
      if (clampedZoom === currentZoom) return

      const nextScrollLeft = getAnchoredZoomScrollLeft({
        anchor,
        maxDurationSeconds: actualDurationRef.current,
        nextZoomLevel: clampedZoom,
      })

      scheduleZoomApply(clampedZoom, nextScrollLeft)
    },
    [scheduleZoomApply],
  )

  const applyZoomWithCursorAnchor = useCallback(
    (newZoomLevel: number) => {
      const container = containerRef.current
      if (!container) return

      const currentZoom = queuedZoomLevelRef.current ?? useZoomStore.getState().level
      const baseScrollLeft =
        queuedZoomScrollLeftRef.current ?? pendingScrollRef.current ?? container.scrollLeft

      applyZoomWithAnchor(
        newZoomLevel,
        getCursorZoomAnchor({
          currentZoomLevel: currentZoom,
          cursorScreenX: zoomCursorXRef.current,
          maxDurationSeconds: actualDurationRef.current,
          scrollLeft: baseScrollLeft,
        }),
      )
    },
    [applyZoomWithAnchor],
  )

  const applyZoomWithPlayheadAnchor = useCallback(
    (newZoomLevel: number) => {
      const container = containerRef.current
      if (!container) return

      const currentZoom = queuedZoomLevelRef.current ?? useZoomStore.getState().level
      const baseScrollLeft =
        queuedZoomScrollLeftRef.current ?? pendingScrollRef.current ?? container.scrollLeft

      applyZoomWithAnchor(
        newZoomLevel,
        getPlayheadZoomAnchor({
          currentFrame: currentFrameRef.current,
          currentZoomLevel: currentZoom,
          fps: useTimelineSettingsStore.getState().fps,
          maxDurationSeconds: actualDurationRef.current,
          scrollLeft: baseScrollLeft,
        }),
      )
    },
    [applyZoomWithAnchor],
  )

  const handleZoomChange = useCallback(
    (newZoom: number) => {
      applyZoomWithPlayheadAnchor(newZoom)
    },
    [applyZoomWithPlayheadAnchor],
  )

  const handleZoomIn = useCallback(() => {
    const currentZoomLevel = queuedZoomLevelRef.current ?? useZoomStore.getState().level
    const newZoomLevel = Math.min(ZOOM_MAX, currentZoomLevel * FINE_ZOOM_FACTOR)
    applyZoomWithPlayheadAnchor(newZoomLevel)
  }, [applyZoomWithPlayheadAnchor])

  const handleZoomOut = useCallback(() => {
    const currentZoomLevel = queuedZoomLevelRef.current ?? useZoomStore.getState().level
    const newZoomLevel = Math.max(ZOOM_MIN, currentZoomLevel / FINE_ZOOM_FACTOR)
    applyZoomWithPlayheadAnchor(newZoomLevel)
  }, [applyZoomWithPlayheadAnchor])

  const containerWidthRef = useRef(containerWidth)
  containerWidthRef.current = containerWidth

  const handleZoomToFit = useCallback(() => {
    const container = containerRef.current
    if (!container) return
    clearQueuedZoomApply()

    const effectiveContainerWidth =
      containerWidthRef.current > 0 ? containerWidthRef.current : container.clientWidth

    const contentDuration = actualDurationRef.current

    const newZoomLevel = getZoomToFitLevel(effectiveContainerWidth, contentDuration)

    pendingScrollRef.current = null
    scrollLeftRef.current = 0
    useZoomStore.getState().setZoomLevelSynchronized(newZoomLevel)
    container.scrollLeft = 0
    syncViewportFromContainer(0, true)
  }, [clearQueuedZoomApply, syncViewportFromContainer])

  const handleZoomTo100 = useCallback(
    (centerFrame: number) => {
      const container = containerRef.current
      if (!container) return
      clearQueuedZoomApply()

      const currentFps = useTimelineSettingsStore.getState().fps

      const targetPixelX = (centerFrame / currentFps) * 100
      const effectiveWidth =
        containerWidthRef.current > 0 ? containerWidthRef.current : container.clientWidth
      const newScrollLeft = Math.max(0, targetPixelX - effectiveWidth / 2)

      pendingScrollRef.current = newScrollLeft
      scrollLeftRef.current = newScrollLeft

      useZoomStore.getState().setZoomLevelSynchronized(1)
    },
    [clearQueuedZoomApply],
  )

  useEffect(() => {
    registerZoomTo100(handleZoomTo100)
    return () => registerZoomTo100(null)
  }, [handleZoomTo100])

  useEffect(() => {
    if (onZoomHandlersReady) {
      onZoomHandlersReady({
        handleZoomChange,
        handleZoomIn,
        handleZoomOut,
        handleZoomToFit,
      })
    }
  }, [handleZoomChange, handleZoomIn, handleZoomOut, handleZoomToFit, onZoomHandlersReady])

  const getVerticalScrollTarget = useCallback(
    (target: EventTarget | null): HTMLDivElement | null => {
      if (!(target instanceof Element)) {
        return null
      }

      return target.closest('[data-track-section-scroll]') as HTMLDivElement | null
    },
    [],
  )

  const startMomentumScroll = useCallback(() => {
    if (momentumIdRef.current !== null) {
      return
    }
    momentumLastTimeRef.current = 0

    const momentumLoop = () => {
      const container = containerRef.current
      if (!container) return

      withPerfMeasure('tl.raf.momentum', () => momentumLoopBody(container))
    }

    const momentumLoopBody = (container: HTMLDivElement) => {
      let hasScrollMomentum = false
      let hasZoomMomentum = false

      const now = performance.now()
      const last = momentumLastTimeRef.current
      momentumLastTimeRef.current = now
      const frames = last === 0 ? 1 : Math.min(4, Math.max(0, (now - last) / MOMENTUM_REF_FRAME_MS))
      const scrollDecay = Math.pow(SCROLL_FRICTION, frames)

      if (Math.abs(velocityXRef.current) > SCROLL_MIN_VELOCITY) {
        container.scrollLeft += velocityXRef.current * frames
        notifyTimelineLiveScroll(container)
        velocityXRef.current *= scrollDecay
        hasScrollMomentum = true
      } else {
        velocityXRef.current = 0
      }

      const verticalScrollTarget = verticalScrollTargetRef.current
      if (verticalScrollTarget && Math.abs(velocityYRef.current) > SCROLL_MIN_VELOCITY) {
        verticalScrollTarget.scrollTop += velocityYRef.current * frames
        velocityYRef.current *= scrollDecay
        hasScrollMomentum = true
      } else {
        velocityYRef.current = 0
      }

      if (Math.abs(velocityZoomRef.current) > ZOOM_MIN_VELOCITY) {
        const timeSinceLastApply = now - lastZoomApplyTimeRef.current

        const newVelocity = velocityZoomRef.current * ZOOM_FRICTION
        const isFinalUpdate = Math.abs(newVelocity) <= ZOOM_MIN_VELOCITY

        if (timeSinceLastApply >= ZOOM_UPDATE_INTERVAL || isFinalUpdate) {
          const currentZoom = useZoomStore.getState().level
          const logZoom = Math.log(currentZoom)
          const newLogZoom = logZoom - velocityZoomRef.current * 1.2
          const newZoomLevel = Math.exp(newLogZoom)
          applyZoomWithCursorAnchor(newZoomLevel)
          lastZoomApplyTimeRef.current = now
        }

        velocityZoomRef.current = newVelocity
        hasZoomMomentum = !isFinalUpdate
      } else {
        velocityZoomRef.current = 0
      }

      if (hasScrollMomentum || hasZoomMomentum) {
        momentumIdRef.current = requestAnimationFrame(momentumLoop)
      } else {
        momentumIdRef.current = null
      }
    }

    momentumIdRef.current = requestAnimationFrame(momentumLoop)
  }, [applyZoomWithCursorAnchor])

  const showZoomInteractionShield = useCallback(() => {
    const shield = zoomInteractionShieldRef.current
    const container = containerRef.current
    if (!shield || !container) return

    const cached = viewportDimsRef.current
    const rect = cached ? null : container.getBoundingClientRect()
    const shieldBounds = getTimelineZoomInteractionShieldBounds({
      left: cached?.left ?? rect?.left ?? 0,
      top: cached?.top ?? rect?.top ?? 0,
      width: cached?.width ?? rect?.width ?? container.clientWidth,
      height: cached?.fullHeight ?? rect?.height ?? container.clientHeight,
    })
    shield.style.left = `${shieldBounds.left}px`
    shield.style.top = `${shieldBounds.top}px`
    shield.style.width = `${shieldBounds.width}px`
    shield.style.height = `${shieldBounds.height}px`
    shield.style.display = 'block'
  }, [])

  useEffect(() => {
    const hideShieldIfSettled = (isZoomInteracting: boolean) => {
      if (isZoomInteracting) return
      const shield = zoomInteractionShieldRef.current
      if (shield) shield.style.display = 'none'
    }

    hideShieldIfSettled(useZoomStore.getState().isZoomInteracting)
    return useZoomStore.subscribe((state, previousState) => {
      if (!state.isZoomInteracting && previousState.isZoomInteracting) {
        hideShieldIfSettled(state.isZoomInteracting)
      }
    })
  }, [])

  useEffect(() => {
    return () => {
      if (momentumIdRef.current !== null) {
        cancelAnimationFrame(momentumIdRef.current)
      }
      if (zoomApplyRafRef.current !== null) {
        cancelAnimationFrame(zoomApplyRafRef.current)
      }
    }
  }, [])

  useEffect(() => {
    const container = containerRef.current
    if (!container) return

    const wheelHandler = (event: WheelEvent) => {
      event.preventDefault()

      const now = performance.now()
      const timeDelta = now - lastWheelTimeRef.current
      lastWheelTimeRef.current = now

      if (timeDelta > SCROLL_GESTURE_TIMEOUT) {
        velocityXRef.current = 0
        velocityYRef.current = 0
        velocityZoomRef.current = 0
      }

      if (event.ctrlKey || event.metaKey) {
        velocityXRef.current = 0
        velocityYRef.current = 0
        velocityZoomRef.current = 0
        showZoomInteractionShield()
        cancelPendingHoverPreview()

        const containerLeft =
          viewportDimsRef.current?.left ?? container.getBoundingClientRect().left
        zoomCursorXRef.current = event.clientX - containerLeft

        const currentZoom = queuedZoomLevelRef.current ?? useZoomStore.getState().level
        applyZoomWithCursorAnchor(computeWheelZoomStep(currentZoom, event.deltaY))
        return
      }

      if (event.altKey) {
        const sectionEl =
          event.target instanceof Element
            ? (event.target.closest('[data-track-section-scroll]') as HTMLElement | null)
            : null
        const zone = sectionEl?.dataset.trackSectionScroll as 'video' | 'audio' | undefined
        if (zone) {
          const delta = event.deltaY > 0 ? -4 : 4
          const currentTracks = useItemsStore.getState().tracks
          const nextTracks = resizeTracksOfKindByDelta(currentTracks, zone, delta)
          if (nextTracks !== currentTracks) {
            useItemsStore.getState().setTracks(nextTracks)
            useTimelineSettingsStore.getState().markDirty()
          }
        }
        return
      }

      velocityZoomRef.current = 0
      const smoothingFactor = 1 - SCROLL_SMOOTHING

      if (event.shiftKey) {
        verticalScrollTargetRef.current = getVerticalScrollTarget(event.target)
        velocityXRef.current = 0
        const delta = (event.deltaX || event.deltaY) * SCROLL_SENSITIVITY
        velocityYRef.current = velocityYRef.current * smoothingFactor + delta * SCROLL_SMOOTHING
      } else {
        verticalScrollTargetRef.current = null
        velocityYRef.current = 0
        const delta = (event.deltaY || event.deltaX) * SCROLL_SENSITIVITY
        velocityXRef.current = velocityXRef.current * smoothingFactor + delta * SCROLL_SMOOTHING
      }

      startMomentumScroll()
    }

    container.addEventListener('wheel', wheelHandler, { passive: false })

    return () => {
      container.removeEventListener('wheel', wheelHandler)
    }
  }, [
    applyZoomWithCursorAnchor,
    cancelPendingHoverPreview,
    getVerticalScrollTarget,
    hasTrackSections,
    showZoomInteractionShield,
    startMomentumScroll,
  ])

  const singleSectionTracks = videoTracks.length > 0 ? videoTracks : audioTracks
  const singleSectionKind = videoTracks.length > 0 ? 'video' : 'audio'
  const singleSectionHeight = videoTracks.length > 0 ? videoPaneHeight : audioPaneHeight
  const singleSectionZoneHeight = videoTracks.length > 0 ? videoZoneHeight : audioZoneHeight
  const singleSectionAnchorTrackId =
    videoTracks.length > 0 ? topZoneAnchorTrackId : bottomZoneAnchorTrackId
  const videoSectionHasOverflow = useTrackSectionHasOverflow(
    videoTracksScrollRef,
    hasTrackSections,
    videoPaneHeight,
    videoTracks.length,
    videoSectionContentHeight,
  )
  const audioSectionHasOverflow = useTrackSectionHasOverflow(
    audioTracksScrollRef,
    hasTrackSections,
    audioPaneHeight,
    audioTracks.length,
    audioSectionContentHeight,
  )
  const singleSectionHasOverflow = useTrackSectionHasOverflow(
    allTracksScrollRef,
    hasTrackSections,
    singleSectionHeight,
    singleSectionTracks.length,
    videoSectionContentHeight,
    audioSectionContentHeight,
  )
  const anyOverflow = hasTrackSections
    ? videoSectionHasOverflow || audioSectionHasOverflow
    : singleSectionHasOverflow

  const trackSurfaceOverlayChildren = useMemo(
    () => (
      <>
        {isDragging && <TimelineGuidelines />}
        <TimelineRecordingOverlay />
      </>
    ),
    [isDragging],
  )

  return (
    <div
      className="flex flex-1 min-h-0 min-w-0 bg-background/30"
      style={
        {
          '--timeline-video-pane-height': `${videoPaneHeight}px`,
          '--timeline-audio-pane-height': `${audioPaneHeight}px`,
          '--timeline-video-zone-height': `${videoZoneHeight}px`,
          '--timeline-audio-zone-height': `${audioZoneHeight}px`,
        } as React.CSSProperties
      }
    >
      <div
        ref={mergedRef}
        data-timeline-scroll-container
        className="timeline-container isolate relative flex flex-1 flex-col overflow-x-auto overflow-y-hidden"
        style={{
          scrollBehavior: 'auto',
          willChange: 'scroll-position',
        }}
        onMouseDownCapture={handleTimelineMouseDownCapture}
        onClick={handleContainerClick}
        onMouseMove={handleTimelineMouseMove}
        onMouseLeave={handleTimelineMouseLeave}
      >
        <div
          ref={zoomInteractionShieldRef}
          data-timeline-zoom-interaction-shield
          data-marquee-ignore
          aria-hidden="true"
          className="fixed z-50"
          style={{ display: 'none' }}
        />

        <TimelineMarqueeLayer
          containerRef={containerRef}
          itemIds={itemIds}
          fps={fps}
          duration={actualDuration}
          onSelectionChange={handleMarqueeSelectionChange}
          onMarqueeActiveChange={handleMarqueeActiveChange}
          onMarqueeGestureEnd={finishMarqueePointerGesture}
          onMarqueeGestureCancel={cancelMarqueePointerGesture}
        />

        {itemIds.length === 0 && (
          <div className="pointer-events-none absolute inset-x-0 bottom-0 top-[64px] z-20 flex items-center justify-center px-6">
            <div className="rounded-xl border border-dashed border-border/80 bg-background/85 px-5 py-4 text-center shadow-lg backdrop-blur-sm">
              <p className="text-sm font-semibold text-foreground">{t('timeline.emptyTitle')}</p>
              <p className="mt-1 text-xs text-muted-foreground">{t('timeline.emptyDescription')}</p>
            </div>
          </div>
        )}

        <TimelineRulerSurface
          duration={actualDuration}
          containerWidth={containerWidth}
          initialWidth={timelineWidth}
          coordinateSurfaceRef={rulerCoordinateSurfaceRef}
        />

        <TimelineSettledContentZoomProvider>
          <TimelineTrackSectionsSurface
            tracksContainerRef={tracksContainerRef}
            fps={fps}
            actualDuration={actualDuration}
            containerWidth={containerWidth}
            initialTimelineWidth={timelineWidth}
            hasTrackSections={hasTrackSections}
            videoTracks={videoTracks}
            audioTracks={audioTracks}
            singleSectionTracks={singleSectionTracks}
            singleSectionKind={singleSectionKind}
            videoPaneHeight={videoPaneHeight}
            audioPaneHeight={audioPaneHeight}
            singleSectionHeight={singleSectionHeight}
            videoZoneHeight={videoZoneHeight}
            audioZoneHeight={audioZoneHeight}
            singleSectionZoneHeight={singleSectionZoneHeight}
            topZoneAnchorTrackId={topZoneAnchorTrackId}
            bottomZoneAnchorTrackId={bottomZoneAnchorTrackId}
            singleSectionAnchorTrackId={singleSectionAnchorTrackId}
            onSectionDividerMouseDown={onSectionDividerMouseDown}
            allTracksScrollRef={allTracksScrollRef}
            videoTracksScrollRef={videoTracksScrollRef}
            audioTracksScrollRef={audioTracksScrollRef}
          >
            {trackSurfaceOverlayChildren}
          </TimelineTrackSectionsSurface>
        </TimelineSettledContentZoomProvider>

        {/* One overlay owns each complete marker across the ruler and tracks. */}
        <TimelinePreviewScrubber inRuler maxFrame={maxTimelineFrame} zIndex={40} />
        <TimelinePlayhead
          inRuler
          maxFrame={maxTimelineFrame}
          topOffsetPx={IO_LANE_HEIGHT}
          coordinateSurfaceRef={rulerCoordinateSurfaceRef}
        />
      </div>

      {anyOverflow && (
        <div className="flex shrink-0 flex-col w-3 bg-background/80">
          {/* Ruler spacer */}
          <div className="shrink-0" style={{ height: `${TIMELINE_RULER_HEIGHT}px` }} />
          {hasTrackSections ? (
            <>
              <TrackSectionScrollbarOverlay
                section="video"
                height={videoPaneHeight}
                scrollRef={videoTracksScrollRef}
              />
              <div className="shrink-0" style={{ height: `${TRACK_SECTION_DIVIDER_HEIGHT}px` }} />
              <TrackSectionScrollbarOverlay
                section="audio"
                height={audioPaneHeight}
                scrollRef={audioTracksScrollRef}
              />
            </>
          ) : (
            <TrackSectionScrollbarOverlay
              section="single"
              height={singleSectionHeight}
              scrollRef={allTracksScrollRef}
            />
          )}
        </div>
      )}
    </div>
  )
})
