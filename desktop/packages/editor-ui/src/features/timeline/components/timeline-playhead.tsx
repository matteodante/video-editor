import { useState, useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from 'react'

import { usePlaybackStore } from '@/shared/state/playback'
import { useMicRecordingStore, isMicRecordingActive } from '@/shared/state/mic-recording-store'
import { useSelectionStore } from '@/shared/state/selection'
import { useZoomStore } from '../stores/zoom-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'

import { createScrubThrottleState, shouldCommitScrubFrame } from '../utils/scrub-throttle'
import {
  frameToPixelsNow,
  getPixelsPerSecondNow,
  pixelsToFrameNow,
} from '../utils/zoom-conversions'
import { withPerfMeasure, perfMarkRender } from '@/shared/logging/perf-marks'
import { PlayheadMarks } from '@/shared/ui/playhead-marks'
import {
  beginTimelineSkimmerScrub,
  endTimelineSkimmerScrub,
  mainTimelineScrubActiveRef,
} from '@/shared/timeline/main-timeline-scrub'
import {
  TIMELINE_SCRUB_VISUAL_FRAME_EVENT,
  getTimelineScrubViewportProgress,
  getTimelineScrubViewportX,
  notifyTimelineScrubVisualFrame,
  type TimelineScrubVisualFrameDetail,
} from '@/shared/timeline/live-scroll-sync'
import { useFollowPlayhead } from '../hooks/use-follow-playhead'
import { getEdgeScrollDelta, getPlayheadEdgeScrollVelocity } from '../utils/playhead-edge-scroll'

interface TimelinePlayheadProps {
  inRuler?: boolean
  maxFrame?: number
  topOffsetPx?: number
  coordinateSurfaceRef?: RefObject<HTMLDivElement | null>
}

function setTranslateXIfChanged(element: HTMLElement, left: number): void {
  const transform = `translate3d(${left}px, 0, 0)`
  if (element.style.transform !== transform) element.style.transform = transform
}

function updatePlayheadPosition(element: HTMLElement | null, frame: number): void {
  if (!element) return
  setTranslateXIfChanged(element, Math.round(frameToPixelsNow(frame)))
}

function getPlayheadDragSurfaces({
  playhead,
  explicitCoordinateSurface,
  inRuler,
}: {
  playhead: HTMLDivElement | null
  explicitCoordinateSurface: HTMLDivElement | null
  inRuler: boolean
}): {
  scrollContainer: HTMLDivElement | null
  coordinateSurface: HTMLDivElement | null
} {
  if (!playhead) {
    return {
      scrollContainer: null,
      coordinateSurface: explicitCoordinateSurface,
    }
  }

  const scrollContainer = playhead.closest<HTMLDivElement>('.timeline-container')
  const fallbackSurface = inRuler
    ? playhead.closest<HTMLDivElement>('.timeline-ruler')
    : playhead.closest<HTMLDivElement>('.timeline-tracks')
  const coordinateSurface = explicitCoordinateSurface ?? (scrollContainer ? null : fallbackSurface)

  return { scrollContainer, coordinateSurface }
}

function getPlayheadPointerX(
  coordinateSurface: HTMLDivElement | null,
  scrollContainer: HTMLDivElement | null,
  clientX: number,
  fallbackX: number,
): number {
  if (coordinateSurface) {
    return clientX - coordinateSurface.getBoundingClientRect().left
  }
  if (scrollContainer) {
    return clientX - scrollContainer.getBoundingClientRect().left + scrollContainer.scrollLeft
  }

  return fallbackX
}

export function TimelinePlayhead({
  inRuler = false,
  maxFrame,
  topOffsetPx = 0,
  coordinateSurfaceRef,
}: TimelinePlayheadProps) {
  perfMarkRender('TimelinePlayhead')
  useFollowPlayhead()
  const setScrubFrame = usePlaybackStore((s) => s.setScrubFrame)

  const [isDragging, setIsDragging] = useState(false)
  const [isExternalDrag, setIsExternalDrag] = useState(false)
  const playheadRef = useRef<HTMLDivElement>(null)
  const isDraggingRef = useRef(false)

  const activeToolRef = useRef(useSelectionStore.getState().activeTool)
  useEffect(() => {
    return useSelectionStore.subscribe((state) => {
      activeToolRef.current = state.activeTool
    })
  }, [])

  const pixelsToFrameRef = useRef(pixelsToFrameNow)
  const setScrubFrameRef = useRef(setScrubFrame)
  const maxFrameRef = useRef(maxFrame)
  const frameToPixelsRef = useRef(frameToPixelsNow)
  const pixelsPerSecondRef = useRef(getPixelsPerSecondNow())

  const rafIdRef = useRef<number | null>(null)
  const scrubClientXRef = useRef<number | null>(null)
  const scrubAnimationTimeRef = useRef<number | null>(null)
  const scrubScrollContainerRef = useRef<HTMLDivElement | null>(null)
  const scrubCoordinateSurfaceRef = useRef<HTMLDivElement | null>(null)
  const scrubScrollBoundsRef = useRef<{ left: number; right: number; width: number } | null>(null)
  const scrubCoordBoundsRef = useRef<{ left: number; right: number; width: number } | null>(null)
  const scrubPlayheadElementsRef = useRef<HTMLElement[]>([])
  const resumePlaybackRafRef = useRef<number | null>(null)
  const skimmerScrubOwnerRef = useRef({})
  const scrubThrottleStateRef = useRef(
    createScrubThrottleState({
      frame: usePlaybackStore.getState().currentFrame,
      nowMs: performance.now(),
    }),
  )
  const setPreviewFrameRef = useRef(usePlaybackStore.getState().setPreviewFrame)
  useEffect(() => {
    return usePlaybackStore.subscribe((state) => {
      setPreviewFrameRef.current = state.setPreviewFrame
    })
  }, [])

  useEffect(() => {
    setScrubFrameRef.current = setScrubFrame
    maxFrameRef.current = maxFrame
  }, [setScrubFrame, maxFrame])

  useEffect(() => {
    isDraggingRef.current = isDragging
    const playbackState = usePlaybackStore.getState()
    updatePlayheadPosition(
      playheadRef.current,
      isDragging && playbackState.previewFrame !== null
        ? playbackState.previewFrame
        : playbackState.currentFrame,
    )
  }, [isDragging])

  useEffect(() => {
    return () => {
      if (resumePlaybackRafRef.current !== null) {
        cancelAnimationFrame(resumePlaybackRafRef.current)
        usePlaybackStore.getState().cancelPlaybackScrubResume()
      }
    }
  }, [])

  useLayoutEffect(() => {
    const updateCurrentPosition = () => {
      const playbackState = usePlaybackStore.getState()
      updatePlayheadPosition(
        playheadRef.current,
        isDraggingRef.current && playbackState.previewFrame !== null
          ? playbackState.previewFrame
          : playbackState.currentFrame,
      )
    }

    updateCurrentPosition()

    const unsubscribePlayback = usePlaybackStore.subscribe((state) => {
      updatePlayheadPosition(
        playheadRef.current,
        isDraggingRef.current && state.previewFrame !== null
          ? state.previewFrame
          : state.currentFrame,
      )
    })
    const unsubscribeZoom = useZoomStore.subscribe((state, previousState) => {
      pixelsPerSecondRef.current = state.pixelsPerSecond
      if (state.pixelsPerSecond !== previousState.pixelsPerSecond) {
        updateCurrentPosition()
      }
    })
    const unsubscribeTimelineSettings = useTimelineSettingsStore.subscribe(
      (state, previousState) => {
        if (state.fps !== previousState.fps) {
          updateCurrentPosition()
        }
      },
    )

    return () => {
      unsubscribePlayback()
      unsubscribeZoom()
      unsubscribeTimelineSettings()
    }
  }, [])

  useEffect(() => {
    const scrollContainer = playheadRef.current?.closest<HTMLDivElement>('.timeline-container')
    if (!scrollContainer) return

    const updateFromLinkedScrub = (event: Event) => {
      const { source, viewportProgress } = (event as CustomEvent<TimelineScrubVisualFrameDetail>)
        .detail
      if (source !== 'keyframe' || !playheadRef.current) return
      const viewportX = getTimelineScrubViewportX(viewportProgress, scrollContainer.clientWidth - 1)
      setTranslateXIfChanged(playheadRef.current, scrollContainer.scrollLeft + viewportX)
    }

    scrollContainer.addEventListener(TIMELINE_SCRUB_VISUAL_FRAME_EVENT, updateFromLinkedScrub)
    return () => {
      scrollContainer.removeEventListener(TIMELINE_SCRUB_VISUAL_FRAME_EVENT, updateFromLinkedScrub)
    }
  }, [])

  useEffect(() => {
    const handleDragStart = () => setIsExternalDrag(true)
    const handleDragEnd = () => setIsExternalDrag(false)

    document.addEventListener('dragstart', handleDragStart)
    document.addEventListener('dragend', handleDragEnd)
    document.addEventListener('drop', handleDragEnd)

    return () => {
      document.removeEventListener('dragstart', handleDragStart)
      document.removeEventListener('dragend', handleDragEnd)
      document.removeEventListener('drop', handleDragEnd)
    }
  }, [])

  const handleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault()
      e.stopPropagation()
      if (isMicRecordingActive(useMicRecordingStore.getState().status)) return
      const playbackState = usePlaybackStore.getState()
      if (resumePlaybackRafRef.current !== null) {
        cancelAnimationFrame(resumePlaybackRafRef.current)
        resumePlaybackRafRef.current = null
        playbackState.cancelPlaybackScrubResume()
      }
      playbackState.beginPlaybackScrub()
      const { scrollContainer, coordinateSurface } = getPlayheadDragSurfaces({
        playhead: playheadRef.current,
        explicitCoordinateSurface: coordinateSurfaceRef?.current ?? null,
        inRuler,
      })
      const pointerX = getPlayheadPointerX(
        coordinateSurface,
        scrollContainer,
        e.clientX,
        frameToPixelsRef.current(playbackState.currentFrame),
      )
      scrubClientXRef.current = e.clientX
      scrubAnimationTimeRef.current = null
      scrubScrollContainerRef.current = scrollContainer
      scrubCoordinateSurfaceRef.current = coordinateSurface
      if (scrollContainer) {
        const rect = scrollContainer.getBoundingClientRect()
        scrubScrollBoundsRef.current = { left: rect.left, right: rect.right, width: rect.width }
      } else {
        scrubScrollBoundsRef.current = null
      }
      if (coordinateSurface) {
        const rect = coordinateSurface.getBoundingClientRect()
        scrubCoordBoundsRef.current = { left: rect.left, right: rect.right, width: rect.width }
      } else {
        scrubCoordBoundsRef.current = null
      }
      scrubPlayheadElementsRef.current = scrollContainer
        ? Array.from(scrollContainer.querySelectorAll<HTMLElement>('[data-timeline-playhead]'))
        : playheadRef.current
          ? [playheadRef.current]
          : []
      scrubThrottleStateRef.current = createScrubThrottleState({
        pointerX,
        frame: playbackState.currentFrame,
        nowMs: performance.now(),
      })
      isDraggingRef.current = true
      mainTimelineScrubActiveRef.current = true
      beginTimelineSkimmerScrub(skimmerScrubOwnerRef.current)
      setPreviewFrameRef.current(null)
      setIsDragging(true)
    },
    [coordinateSurfaceRef, inRuler],
  )

  useEffect(() => {
    if (!isDragging) return
    const skimmerScrubOwner = skimmerScrubOwnerRef.current

    const originalCursor = document.body.style.cursor
    document.body.style.cursor = 'ew-resize'

    const invalidateDragBounds = () => {
      scrubScrollBoundsRef.current = null
      scrubCoordBoundsRef.current = null
    }
    const resizeObserver =
      typeof ResizeObserver !== 'undefined' ? new ResizeObserver(invalidateDragBounds) : null
    if (resizeObserver) {
      if (scrubScrollContainerRef.current) resizeObserver.observe(scrubScrollContainerRef.current)
      if (scrubCoordinateSurfaceRef.current) resizeObserver.observe(scrubCoordinateSurfaceRef.current)
    }
    window.addEventListener('resize', invalidateDragBounds)

    const runScrubLoop = (timestamp: number) => {
      rafIdRef.current = null
      const clientX = scrubClientXRef.current
      if (clientX === null) return

      withPerfMeasure('tl.raf.playheadScrub', () => {
        const scrollContainer = scrubScrollContainerRef.current
        const coordinateSurface = scrubCoordinateSurfaceRef.current
        let bounds = scrubScrollBoundsRef.current
        if (!bounds && scrollContainer) {
          const rect = scrollContainer.getBoundingClientRect()
          bounds = { left: rect.left, right: rect.right, width: rect.width }
          scrubScrollBoundsRef.current = bounds
        }
        let coordinateBounds = scrubCoordBoundsRef.current
        if (!coordinateBounds && coordinateSurface) {
          const rect = coordinateSurface.getBoundingClientRect()
          coordinateBounds = { left: rect.left, right: rect.right, width: rect.width }
          scrubCoordBoundsRef.current = coordinateBounds
        }

        if (scrollContainer && bounds) {
          const velocity = getPlayheadEdgeScrollVelocity(clientX, bounds)
          const canScroll =
            (velocity < 0 && scrollContainer.scrollLeft > 0) ||
            (velocity > 0 &&
              scrollContainer.scrollLeft + scrollContainer.clientWidth <
                scrollContainer.scrollWidth)
          if (velocity !== 0 && canScroll) {
            const previousTimestamp = scrubAnimationTimeRef.current ?? timestamp - 1000 / 60
            const prevScrollLeft = scrollContainer.scrollLeft
            scrollContainer.scrollLeft += getEdgeScrollDelta(velocity, timestamp, previousTimestamp)
            const actualDelta = scrollContainer.scrollLeft - prevScrollLeft
            if (actualDelta !== 0 && coordinateBounds && coordinateSurface && scrollContainer.contains(coordinateSurface)) {
              coordinateBounds = {
                left: coordinateBounds.left - actualDelta,
                right: coordinateBounds.right - actualDelta,
                width: coordinateBounds.width,
              }
              scrubCoordBoundsRef.current = coordinateBounds
            }
            scrubAnimationTimeRef.current = timestamp
          } else {
            scrubAnimationTimeRef.current = null
          }
        }

        const activeCoordinateBounds = coordinateBounds ?? bounds
        if (!activeCoordinateBounds) return

        const scrollLeft = scrollContainer?.scrollLeft ?? 0
        const coordinateScrollOffset = coordinateSurface ? 0 : scrollLeft
        const pointerX = clientX - activeCoordinateBounds.left + coordinateScrollOffset
        let targetFrame = Math.max(0, Math.round(pixelsToFrameRef.current(pointerX)))
        if (maxFrameRef.current !== undefined) {
          targetFrame = Math.min(targetFrame, maxFrameRef.current)
        }

        if (
          shouldCommitScrubFrame({
            state: scrubThrottleStateRef.current,
            pointerX,
            targetFrame,
            pixelsPerSecond: pixelsPerSecondRef.current,
            nowMs: performance.now(),
          })
        ) {
          setScrubFrameRef.current(targetFrame)
        }

        const viewportBounds = bounds ?? activeCoordinateBounds
        const frameTimelineX = Math.round(frameToPixelsRef.current(targetFrame))
        const maxTimelineX =
          maxFrameRef.current === undefined
            ? undefined
            : Math.round(frameToPixelsRef.current(maxFrameRef.current))
        const visualTimelineX = Math.max(
          scrollLeft,
          Math.min(
            frameTimelineX,
            scrollLeft + Math.max(0, viewportBounds.width - 1),
            maxTimelineX ?? Number.POSITIVE_INFINITY,
          ),
        )
        for (const element of scrubPlayheadElementsRef.current) {
          setTranslateXIfChanged(element, visualTimelineX)
        }
        notifyTimelineScrubVisualFrame(scrollContainer, {
          frame: targetFrame,
          source: 'main',
          viewportProgress: getTimelineScrubViewportProgress(
            visualTimelineX - scrollLeft,
            viewportBounds.width - 1,
          ),
        })
      })

      if (isDraggingRef.current) rafIdRef.current = requestAnimationFrame(runScrubLoop)
    }

    const handleMouseMove = (e: MouseEvent) => {
      scrubClientXRef.current = e.clientX
    }

    const finishDrag = (resumePlayback: boolean, clientX = scrubClientXRef.current) => {
      if (!isDraggingRef.current) return
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current)
        rafIdRef.current = null
      }

      const scrollContainer = scrubScrollContainerRef.current
      const coordinateSurface = scrubCoordinateSurfaceRef.current
      const bounds =
        coordinateSurface?.getBoundingClientRect() ?? scrollContainer?.getBoundingClientRect()
      if (clientX !== null && bounds) {
        const pointerX =
          clientX - bounds.left + (coordinateSurface ? 0 : (scrollContainer?.scrollLeft ?? 0))
        let frame = Math.max(0, Math.round(pixelsToFrameRef.current(pointerX)))
        if (maxFrameRef.current !== undefined) frame = Math.min(frame, maxFrameRef.current)
        usePlaybackStore.getState().finishScrub(frame)
      } else {
        setPreviewFrameRef.current(null)
      }

      // A round trip within one throttle interval can leave the store unchanged.
      // Restore both DOM cursors even when no subscriber was notified.
      const committedFrame = usePlaybackStore.getState().currentFrame
      for (const element of scrubPlayheadElementsRef.current) updatePlayheadPosition(element, committedFrame)
      isDraggingRef.current = false
      scrubClientXRef.current = null
      scrubAnimationTimeRef.current = null
      scrubScrollContainerRef.current = null
      scrubCoordinateSurfaceRef.current = null
      scrubScrollBoundsRef.current = null
      scrubCoordBoundsRef.current = null
      scrubPlayheadElementsRef.current = []
      mainTimelineScrubActiveRef.current = false
      endTimelineSkimmerScrub(skimmerScrubOwner)
      setIsDragging(false)

      if (resumePlayback) {
        resumePlaybackRafRef.current = requestAnimationFrame(() => {
          resumePlaybackRafRef.current = null
          usePlaybackStore.getState().resumePlaybackAfterScrub()
        })
      } else {
        usePlaybackStore.getState().cancelPlaybackScrubResume()
      }
    }
    const handleMouseUp = (event: MouseEvent) => finishDrag(true, event.clientX)
    const handleWindowBlur = () => finishDrag(false)

    document.addEventListener('mousemove', handleMouseMove)
    document.addEventListener('mouseup', handleMouseUp)
    window.addEventListener('blur', handleWindowBlur)
    rafIdRef.current = requestAnimationFrame(runScrubLoop)

    return () => {
      document.removeEventListener('mousemove', handleMouseMove)
      document.removeEventListener('mouseup', handleMouseUp)
      window.removeEventListener('blur', handleWindowBlur)
      window.removeEventListener('resize', invalidateDragBounds)
      resizeObserver?.disconnect()
      document.body.style.cursor = originalCursor
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current)
        rafIdRef.current = null
      }
      scrubAnimationTimeRef.current = null
      scrubScrollBoundsRef.current = null
      scrubCoordBoundsRef.current = null
      mainTimelineScrubActiveRef.current = false
      endTimelineSkimmerScrub(skimmerScrubOwner)
    }
  }, [isDragging])

  return (
    <div
      ref={playheadRef}
      data-timeline-playhead={inRuler ? 'ruler' : 'tracks'}
      className="absolute top-0 bottom-0"
      style={{
        pointerEvents: 'none',
        zIndex: 9999,
        contain: 'layout style',
        willChange: 'transform',
      }}
    >
      {/* Shared line + (ruler-only) flag handle. */}
      <PlayheadMarks handle={inRuler ? 'flag' : 'none'} topOffsetPx={topOffsetPx} />

      {/* Invisible larger hit area over the flag — draggable to scrub. */}
      {inRuler && (
        <div
          data-playhead-handle
          className="absolute"
          style={{
            top: `${topOffsetPx}px`,
            left: '0px',
            width: '20px',
            height: '20px',
            transform: 'translateX(-50%)',
            cursor: activeToolRef.current === 'razor' ? 'default' : 'ew-resize',
            pointerEvents: activeToolRef.current === 'razor' || isExternalDrag ? 'none' : 'auto',
            backgroundColor: 'transparent',
          }}
          onMouseDown={handleMouseDown}
        />
      )}
    </div>
  )
}
