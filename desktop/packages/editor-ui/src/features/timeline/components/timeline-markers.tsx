import { useCallback, useRef, useState, useEffect, useMemo, memo } from 'react'

import { useMarkersStore } from '../stores/markers-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { setInOutPoints, setInOutPointsWithoutHistory } from '../stores/actions/marker-actions'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePreviewCacheStore } from '@/shared/state/preview-cache'
import { useMicRecordingStore, isMicRecordingActive } from '@/shared/state/mic-recording-store'
import { useSelectionStore } from '@/shared/state/selection'
import { perfMarkRender } from '@/shared/logging/perf-marks'

import { TimelineInOutMarkers } from './timeline-in-out-markers'
import { TimelineProjectMarkers } from './timeline-project-markers'
import { previewScrubberSuppressRef } from './preview-scrubber-suppress'
import { beginIoPointerDrag, IoRangeStrip } from '@/shared/timeline/io-range'
import {
  beginTimelineSkimmerScrub,
  endTimelineSkimmerScrub,
  mainTimelineScrubActiveRef,
} from '@/shared/timeline/main-timeline-scrub'
import {
  getTimelineScrubViewportProgress,
  notifyTimelineScrubVisualFrame,
} from '@/shared/timeline/live-scroll-sync'
import { useSettingsStore } from '@/features/timeline/deps/settings'

import { useTimelineCommittedZoomContext } from '../contexts/timeline-zoom-context'
import { useZoomStore } from '../stores/zoom-store'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { createScrubThrottleState, shouldCommitScrubFrame } from '../utils/scrub-throttle'
import { EDITOR_LAYOUT_CSS_VALUES, getEditorLayout } from '@/config/editor-layout'
import { sanitizeInOutPoints } from '../utils/in-out-points'
import { frameToPixelsNow, pixelsToFrameNow } from '../utils/zoom-conversions'
import { getEdgeScrollDelta, getPlayheadEdgeScrollVelocity } from '../utils/playhead-edge-scroll'
import { drawTimelineRulerViewportCanvas } from './timeline-ruler-viewport-canvas'

interface TimelineMarkersProps {
  duration: number
  width?: number
}

export const IO_LANE_HEIGHT = 12

function applyMainTimelineScrubVisual({
  scrollContainer,
  viewportRect,
  frame,
  maxFrame,
  frameToPixels,
  playheadElements,
}: {
  scrollContainer: HTMLDivElement | null
  viewportRect: Pick<DOMRect, 'left' | 'width'> | null
  frame: number
  maxFrame: number
  frameToPixels: (frame: number) => number
  playheadElements: HTMLElement[]
}): void {
  if (!scrollContainer || !viewportRect) return
  const frameTimelineX = Math.round(frameToPixels(frame))
  const visualTimelineX = Math.max(
    scrollContainer.scrollLeft,
    Math.min(
      frameTimelineX,
      scrollContainer.scrollLeft + Math.max(0, viewportRect.width - 1),
      Math.round(frameToPixels(maxFrame)),
    ),
  )
  for (const element of playheadElements) {
    element.style.transform = `translate3d(${visualTimelineX}px, 0, 0)`
  }
  notifyTimelineScrubVisualFrame(scrollContainer, {
    frame,
    source: 'main',
    viewportProgress: getTimelineScrubViewportProgress(
      visualTimelineX - scrollContainer.scrollLeft,
      viewportRect.width - 1,
    ),
  })
}

function applyMainTimelineEdgeScroll(
  scrollContainer: HTMLDivElement | null,
  viewportRect: Pick<DOMRect, 'left' | 'right'> | null,
  clientX: number,
  timestamp: number,
  previousTimestamp: number | null,
): number | null {
  if (!scrollContainer || !viewportRect) return null
  const velocity = getPlayheadEdgeScrollVelocity(clientX, viewportRect)
  const canScroll =
    (velocity < 0 && scrollContainer.scrollLeft > 0) ||
    (velocity > 0 &&
      scrollContainer.scrollLeft + scrollContainer.clientWidth < scrollContainer.scrollWidth)
  if (velocity === 0 || !canScroll) return null

  scrollContainer.scrollLeft += getEdgeScrollDelta(
    velocity,
    timestamp,
    previousTimestamp ?? timestamp - 1000 / 60,
  )
  return timestamp
}

export const TimelineMarkers = memo(function TimelineMarkers({
  duration,
  width,
}: TimelineMarkersProps) {
  perfMarkRender('TimelineMarkers')
  const editorDensity = useSettingsStore((s) => s.editorDensity)
  const editorLayout = getEditorLayout(editorDensity)
  const { frameToPixels } = useTimelineCommittedZoomContext()
  const fps = useTimelineSettingsStore((s) => s.fps)
  const inPoint = useMarkersStore((s) => s.inPoint)
  const outPoint = useMarkersStore((s) => s.outPoint)
  const setCurrentFrame = usePlaybackStore((s) => s.setCurrentFrame)
  const setScrubFrame = usePlaybackStore((s) => s.setScrubFrame)
  const pause = usePlaybackStore((s) => s.pause)
  const selectMarker = useSelectionStore((s) => s.selectMarker)
  const cachedRanges = usePreviewCacheStore((s) => s.cachedRanges)
  const ramPreviewActive = usePreviewCacheStore((s) => s.active)
  const ramPreviewFrame = usePreviewCacheStore((s) => s.currentFrame)

  const containerRef = useRef<HTMLDivElement>(null)
  const rulerCanvasRef = useRef<HTMLCanvasElement>(null)
  const [viewportWidth, setViewportWidth] = useState(0)
  const [isDragging, setIsDragging] = useState(false)
  const [isRangeDragging, setIsRangeDragging] = useState(false)

  const pixelsToFrameRef = useRef(pixelsToFrameNow)
  const frameToPixelsRef = useRef(frameToPixels)
  const setCurrentFrameRef = useRef(setCurrentFrame)
  const setScrubFrameRef = useRef(setScrubFrame)
  const setPreviewFrameRef = useRef(usePlaybackStore.getState().setPreviewFrame)
  useEffect(() => {
    return usePlaybackStore.subscribe((state) => {
      setPreviewFrameRef.current = state.setPreviewFrame
    })
  }, [])
  const pauseRef = useRef(pause)
  const fpsRef = useRef(fps)
  const durationRef = useRef(duration)
  const inPointRef = useRef(inPoint)
  const outPointRef = useRef(outPoint)
  const rangeDragCleanupRef = useRef<(() => void) | null>(null)
  const maxFrame = Math.max(1, Math.floor(duration * fps))
  const sanitizedInOutPoints = useMemo(
    () => sanitizeInOutPoints({ inPoint, outPoint, maxFrame }),
    [inPoint, outPoint, maxFrame],
  )
  const safeInPoint = sanitizedInOutPoints.inPoint
  const safeOutPoint = sanitizedInOutPoints.outPoint

  useEffect(() => {
    frameToPixelsRef.current = frameToPixels
    setCurrentFrameRef.current = setCurrentFrame
    setScrubFrameRef.current = setScrubFrame
    pauseRef.current = pause
    fpsRef.current = fps
    durationRef.current = duration
    inPointRef.current = safeInPoint
    outPointRef.current = safeOutPoint
  }, [
    frameToPixels,
    setCurrentFrame,
    setScrubFrame,
    pause,
    fps,
    duration,
    safeInPoint,
    safeOutPoint,
  ])

  useEffect(() => {
    if (safeInPoint === inPoint && safeOutPoint === outPoint) {
      return
    }

    setInOutPointsWithoutHistory(safeInPoint, safeOutPoint, { keepAutoMark: true })
  }, [inPoint, outPoint, safeInPoint, safeOutPoint])

  const scrollLeftRef = useRef(0)
  const rafIdRef = useRef<number | null>(null)
  const syncRulerScrollRef = useRef<(() => void) | null>(null)
  const hoverPreviewRafRef = useRef<number | null>(null)
  const pendingHoverPreviewFrameRef = useRef<number | null>(null)
  const containerLeftRef = useRef<number | null>(null)
  const invalidateContainerLeft = useCallback(() => {
    containerLeftRef.current = null
  }, [])
  const cancelHoverPreviewRaf = useCallback(() => {
    if (hoverPreviewRafRef.current !== null) {
      cancelAnimationFrame(hoverPreviewRafRef.current)
      hoverPreviewRafRef.current = null
    }
    pendingHoverPreviewFrameRef.current = null
  }, [])

  const scrollContainerRef = useRef<HTMLDivElement | null>(null)
  const scrubViewportRectRef = useRef<{ left: number; right: number; width: number } | null>(null)
  const scrubMouseClientXRef = useRef<number>(0)
  const scrubRAFIdRef = useRef<number | null>(null)
  const scrubAnimationTimeRef = useRef<number | null>(null)
  const scrubPlayheadElementsRef = useRef<HTMLElement[]>([])
  const skimmerScrubOwnerRef = useRef({})
  const isScrubActiveRef = useRef(false)
  const scrubThrottleStateRef = useRef(createScrubThrottleState())

  useEffect(() => {
    if (!containerRef.current) return

    const scrollContainer = containerRef.current.closest('.timeline-container') as HTMLElement
    if (!scrollContainer) return

    const scheduleRulerRedraw = () => {
      if (rafIdRef.current !== null) return
      rafIdRef.current = requestAnimationFrame(() => {
        rafIdRef.current = null
        syncRulerScrollRef.current?.()
      })
    }

    const updateViewport = () => {
      invalidateContainerLeft()
      scrubViewportRectRef.current = null
      const nextWidth = scrollContainer.clientWidth
      setViewportWidth(nextWidth)
      scheduleRulerRedraw()
    }

    const updateScroll = () => {
      invalidateContainerLeft()
      const newScrollLeft = scrollContainer.scrollLeft
      if (newScrollLeft !== scrollLeftRef.current) {
        scrollLeftRef.current = newScrollLeft
        scheduleRulerRedraw()
      }
    }

    const handleVisibilityChange = () => {
      if (!document.hidden) scheduleRulerRedraw()
    }
    const rulerCanvas = rulerCanvasRef.current
    const handleContextRestored = () => scheduleRulerRedraw()

    updateViewport()
    scrollLeftRef.current = scrollContainer.scrollLeft

    let viewportRaf = 0
    const scheduleViewportUpdate = () => {
      if (viewportRaf) return
      viewportRaf = window.requestAnimationFrame(() => {
        viewportRaf = 0
        updateViewport()
      })
    }

    const resizeObserver = new ResizeObserver(scheduleViewportUpdate)
    resizeObserver.observe(scrollContainer)
    resizeObserver.observe(containerRef.current)
    scrollContainer.addEventListener('scroll', updateScroll, { passive: true })
    window.addEventListener('resize', scheduleViewportUpdate)
    document.addEventListener('visibilitychange', handleVisibilityChange)
    rulerCanvas?.addEventListener('contextrestored', handleContextRestored)

    return () => {
      if (viewportRaf) window.cancelAnimationFrame(viewportRaf)
      resizeObserver.disconnect()
      scrollContainer.removeEventListener('scroll', updateScroll)
      window.removeEventListener('resize', scheduleViewportUpdate)
      document.removeEventListener('visibilitychange', handleVisibilityChange)
      rulerCanvas?.removeEventListener('contextrestored', handleContextRestored)
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current)
      }
    }
  }, [invalidateContainerLeft])

  const canvasHeight = editorLayout.timelineRulerHeight - IO_LANE_HEIGHT

  const canvasHeightRef = useRef(canvasHeight)
  const viewportWidthRef = useRef(viewportWidth)
  canvasHeightRef.current = canvasHeight
  viewportWidthRef.current = viewportWidth

  const syncRulerScroll = useCallback(() => {
    const rulerCanvas = rulerCanvasRef.current
    if (!rulerCanvas) return
    drawTimelineRulerViewportCanvas({
      canvas: rulerCanvas,
      scrollLeft: scrollLeftRef.current,
      viewportWidth: viewportWidthRef.current,
      canvasHeight: canvasHeightRef.current,
      pixelsPerSecond: useZoomStore.getState().pixelsPerSecond,
      fps: fpsRef.current,
    })
  }, [])
  syncRulerScrollRef.current = syncRulerScroll

  useEffect(() => {
    return useZoomStore.subscribe((state, previousState) => {
      if (state.pixelsPerSecond === previousState.pixelsPerSecond) return

      if (rafIdRef.current !== null) return
      rafIdRef.current = requestAnimationFrame(() => {
        rafIdRef.current = null
        syncRulerScrollRef.current?.()
      })
    })
  }, [])

  useEffect(() => {
    syncRulerScroll()
  }, [fps, canvasHeight, viewportWidth, syncRulerScroll])

  const runUnifiedScrubLoop = useCallback((timestamp: number) => {
    if (!isScrubActiveRef.current || !containerRef.current) {
      scrubRAFIdRef.current = null
      return
    }

    const scrollContainer = scrollContainerRef.current
    if (!scrollContainer) {
      scrubRAFIdRef.current = null
      return
    }
    const mouseClientX = scrubMouseClientXRef.current
    let viewportRect = scrubViewportRectRef.current
    if (!viewportRect) {
      const rect = scrollContainer.getBoundingClientRect()
      viewportRect = { left: rect.left, right: rect.right, width: rect.width }
      scrubViewportRectRef.current = viewportRect
    }

    const edgeScrolledAt = applyMainTimelineEdgeScroll(
      scrollContainer,
      viewportRect,
      mouseClientX,
      timestamp,
      scrubAnimationTimeRef.current,
    )
    if (edgeScrolledAt !== null) {
      invalidateContainerLeft()
    }
    scrubAnimationTimeRef.current = edgeScrolledAt

    const x = mouseClientX - viewportRect.left + scrollContainer.scrollLeft

    const maxFrame = Math.floor(durationRef.current * fpsRef.current)
    const frame = Math.min(maxFrame, Math.max(0, Math.round(pixelsToFrameRef.current(x))))

    const nowMs = performance.now()
    if (
      shouldCommitScrubFrame({
        state: scrubThrottleStateRef.current,
        pointerX: x,
        targetFrame: frame,
        pixelsPerSecond: useZoomStore.getState().pixelsPerSecond,
        nowMs,
      })
    ) {
      setScrubFrameRef.current(frame)
    }

    applyMainTimelineScrubVisual({
      scrollContainer,
      viewportRect,
      frame,
      maxFrame,
      frameToPixels: frameToPixelsNow,
      playheadElements: scrubPlayheadElementsRef.current,
    })

    scrubRAFIdRef.current = requestAnimationFrame(runUnifiedScrubLoop)
  }, [])

  const getTimelineXFromClientX = useCallback((clientX: number): number => {
    if (!containerRef.current) return 0
    if (containerLeftRef.current === null) {
      containerLeftRef.current = containerRef.current.getBoundingClientRect().left
    }
    return clientX - containerLeftRef.current
  }, [])

  const getFrameFromClientX = useCallback(
    (clientX: number): number => {
      const x = getTimelineXFromClientX(clientX)
      const maxFrame = Math.floor(durationRef.current * fpsRef.current)
      return Math.min(maxFrame, Math.max(0, Math.round(pixelsToFrameRef.current(x))))
    },
    [getTimelineXFromClientX],
  )

  const handleRulerMouseMove = useCallback(
    (e: React.MouseEvent) => {
      // The playhead handle listens on window. A move over the ruler must
      // reach that listener without scheduling a competing hover preview.
      if (mainTimelineScrubActiveRef.current || e.buttons || isDragging || isRangeDragging ||
          usePlaybackStore.getState().isPlaying) return
      e.stopPropagation()

      const frame = getFrameFromClientX(e.clientX)
      pendingHoverPreviewFrameRef.current = frame
      if (hoverPreviewRafRef.current !== null) return
      hoverPreviewRafRef.current = requestAnimationFrame(() => {
        hoverPreviewRafRef.current = null
        const nextFrame = pendingHoverPreviewFrameRef.current
        pendingHoverPreviewFrameRef.current = null
        if (nextFrame !== null && !mainTimelineScrubActiveRef.current && !usePlaybackStore.getState().isPlaying) {
          setPreviewFrameRef.current(nextFrame)
        }
      })
    },
    [getFrameFromClientX, isDragging, isRangeDragging],
  )

  const handleRulerMouseLeave = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      if (mainTimelineScrubActiveRef.current || isDragging || isRangeDragging) return

      const timelineContainer = e.currentTarget.closest('[data-timeline-scroll-container]')
      if (e.relatedTarget instanceof Node && timelineContainer?.contains(e.relatedTarget)) {
        cancelHoverPreviewRaf()
        return
      }

      cancelHoverPreviewRaf()
      setPreviewFrameRef.current(null)
    },
    [cancelHoverPreviewRaf, isDragging, isRangeDragging],
  )

  useEffect(() => () => cancelHoverPreviewRaf(), [cancelHoverPreviewRaf])

  const handleRangeMouseDown = useCallback(
    (e: React.PointerEvent) => {
      const startIn = inPointRef.current
      const startOut = outPointRef.current
      if (startIn === null || startOut === null) return

      const startTimelineX = getTimelineXFromClientX(e.clientX)
      const rangeTop = e.currentTarget.getBoundingClientRect().top
      const originalCursor = document.body.style.cursor
      let lastIn = startIn
      let lastOut = startOut

      const cleanup = beginIoPointerDrag(
        e,
        (clientX) => {
          const deltaFrames = Math.round(
            pixelsToFrameRef.current(getTimelineXFromClientX(clientX)) -
              pixelsToFrameRef.current(startTimelineX),
          )
          const span = Math.max(1, startOut - startIn)
          const maxIn = Math.max(0, Math.floor(durationRef.current * fpsRef.current) - span)
          const nextIn = Math.max(0, Math.min(startIn + deltaFrames, maxIn))
          const nextOut = nextIn + span
          const label = `${formatTimecodeCompact(nextIn, fpsRef.current)} → ${formatTimecodeCompact(nextOut, fpsRef.current)}`
          const scrollContainer = containerRef.current?.closest(
            '.timeline-container',
          ) as HTMLDivElement | null
          const coordinateBox = scrollContainer ?? containerRef.current
          const coordinateRect = coordinateBox?.getBoundingClientRect()
          const scrollLeft = scrollContainer?.scrollLeft ?? 0
          const rangeLeft = (coordinateRect?.left ?? 0) + frameToPixels(nextIn) - scrollLeft
          const rangeRight = (coordinateRect?.left ?? 0) + frameToPixels(nextOut) - scrollLeft
          const visibleLeft = coordinateRect
            ? Math.max(coordinateRect.left, Math.min(coordinateRect.right, rangeLeft))
            : rangeLeft
          const visibleRight = coordinateRect
            ? Math.max(coordinateRect.left, Math.min(coordinateRect.right, rangeRight))
            : rangeRight
          const readout = {
            label,
            x: (visibleLeft + visibleRight) / 2,
            y: rangeTop + IO_LANE_HEIGHT,
          }
          if (nextIn === lastIn && nextOut === lastOut) return readout
          setInOutPointsWithoutHistory(nextIn, nextOut)
          setPreviewFrameRef.current(nextIn)
          lastIn = nextIn
          lastOut = nextOut
          return readout
        },
        () => {
          document.body.style.cursor = originalCursor
          previewScrubberSuppressRef.current = false
          setPreviewFrameRef.current(null)
          if (lastIn !== startIn || lastOut !== startOut) {
            setInOutPoints(lastIn, lastOut)
          }
          setIsRangeDragging(false)
          rangeDragCleanupRef.current = null
        },
      )
      if (!cleanup) return
      document.body.style.cursor = 'move'
      previewScrubberSuppressRef.current = true
      setIsRangeDragging(true)
      rangeDragCleanupRef.current = cleanup
    },
    [frameToPixels, getTimelineXFromClientX],
  )

  const handleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault()
      e.stopPropagation()
      if (!containerRef.current) return

      if (isMicRecordingActive(useMicRecordingStore.getState().status)) return

      cancelHoverPreviewRaf()

      const { selectedMarkerId } = useSelectionStore.getState()
      if (selectedMarkerId) {
        selectMarker(null)
      }

      scrollContainerRef.current = containerRef.current.closest(
        '.timeline-container',
      ) as HTMLDivElement | null
      scrubPlayheadElementsRef.current = scrollContainerRef.current
        ? Array.from(
            scrollContainerRef.current.querySelectorAll<HTMLElement>('[data-timeline-playhead]'),
          )
        : []

      scrubMouseClientXRef.current = e.clientX
      scrubAnimationTimeRef.current = null
      isScrubActiveRef.current = true
      mainTimelineScrubActiveRef.current = true
      beginTimelineSkimmerScrub(skimmerScrubOwnerRef.current)

      pauseRef.current()

      const rect = scrollContainerRef.current?.getBoundingClientRect() ?? null
      const viewportRect = rect ? { left: rect.left, right: rect.right, width: rect.width } : null
      scrubViewportRectRef.current = viewportRect
      const x = viewportRect
        ? e.clientX - viewportRect.left + scrollContainerRef.current!.scrollLeft
        : getTimelineXFromClientX(e.clientX)
      const maxFrame = Math.floor(durationRef.current * fpsRef.current)
      const frame = Math.min(maxFrame, Math.max(0, Math.round(pixelsToFrameRef.current(x))))
      setScrubFrameRef.current(frame)
      applyMainTimelineScrubVisual({
        scrollContainer: scrollContainerRef.current,
        viewportRect,
        frame,
        maxFrame,
        frameToPixels: frameToPixelsNow,
        playheadElements: scrubPlayheadElementsRef.current,
      })
      scrubThrottleStateRef.current = createScrubThrottleState({
        pointerX: x,
        frame,
        nowMs: performance.now(),
      })

      setIsDragging(true)

      if (scrubRAFIdRef.current === null) {
        scrubRAFIdRef.current = requestAnimationFrame(runUnifiedScrubLoop)
      }
    },
    [selectMarker, runUnifiedScrubLoop],
  )

  useEffect(() => {
    if (!isDragging) return
    const skimmerScrubOwner = skimmerScrubOwnerRef.current

    const originalCursor = document.body.style.cursor
    document.body.style.cursor = 'ew-resize'

    const handleMouseMove = (e: MouseEvent) => {
      scrubMouseClientXRef.current = e.clientX
    }

    const handleMouseUp = (event: MouseEvent | FocusEvent) => {
      if (!isScrubActiveRef.current) return
      cancelHoverPreviewRaf()
      isScrubActiveRef.current = false
      if (scrubRAFIdRef.current !== null) {
        cancelAnimationFrame(scrubRAFIdRef.current)
        scrubRAFIdRef.current = null
      }
      // The final move can be coalesced into mouseup. Blur has no pointer coordinates.
      const clientX = 'clientX' in event ? event.clientX : scrubMouseClientXRef.current
      invalidateContainerLeft()
      const finalFrame = getFrameFromClientX(clientX)
      usePlaybackStore.getState().finishScrub(finalFrame)
      const finalTimelineX = Math.round(frameToPixelsNow(finalFrame))
      for (const element of scrubPlayheadElementsRef.current) {
        element.style.transform = `translate3d(${finalTimelineX}px, 0, 0)`
      }
      scrubAnimationTimeRef.current = null
      scrubViewportRectRef.current = null
      scrubPlayheadElementsRef.current = []
      setIsDragging(false)
      mainTimelineScrubActiveRef.current = false
      endTimelineSkimmerScrub(skimmerScrubOwner)
    }

    document.addEventListener('mousemove', handleMouseMove)
    document.addEventListener('mouseup', handleMouseUp)
    window.addEventListener('blur', handleMouseUp)

    return () => {
      document.removeEventListener('mousemove', handleMouseMove)
      document.removeEventListener('mouseup', handleMouseUp)
      window.removeEventListener('blur', handleMouseUp)
      document.body.style.cursor = originalCursor
      isScrubActiveRef.current = false
      mainTimelineScrubActiveRef.current = false
      endTimelineSkimmerScrub(skimmerScrubOwner)
      if (scrubRAFIdRef.current !== null) {
        cancelAnimationFrame(scrubRAFIdRef.current)
        scrubRAFIdRef.current = null
      }
      scrubAnimationTimeRef.current = null
      scrubPlayheadElementsRef.current = []
    }
  }, [getFrameFromClientX, invalidateContainerLeft, isDragging])

  useEffect(() => () => rangeDragCleanupRef.current?.(), [])

  return (
    <div
      ref={containerRef}
      className="border-b border-border/80 relative"
      onMouseDown={handleMouseDown}
      onMouseMove={handleRulerMouseMove}
      onMouseLeave={handleRulerMouseLeave}
      style={{
        background: 'oklch(0.22 0 0 / 0.22)',
        userSelect: 'none',
        cursor: 'ew-resize',
        height: EDITOR_LAYOUT_CSS_VALUES.timelineRulerHeight,
        width: width ? `${width}px` : undefined,
        minWidth: width ? `${width}px` : undefined,
      }}
    >
      {/* Viewport-sized ruler canvas below the IO lane. */}
      <div
        className="absolute left-0 right-0 bottom-0 pointer-events-none"
        style={{ top: IO_LANE_HEIGHT }}
      >
        <canvas
          ref={rulerCanvasRef}
          data-main-timeline-ruler-canvas
          aria-hidden="true"
          className="sticky left-0 block pointer-events-none text-[10px] text-muted-foreground"
          style={{
            width: viewportWidth || undefined,
            height: canvasHeight,
            contain: 'layout paint',
          }}
        />
      </div>

      {/* IO lane backdrop + divider so the in/out bar reads as its own track
          rather than floating over the ruler ticks. */}
      <div
        className="absolute left-0 right-0 top-0 border-b border-border/70 bg-black/25 pointer-events-none"
        style={{ height: IO_LANE_HEIGHT, zIndex: 8 }}
      />

      {/* Draggable in/out strip — its own lane at the top of the ruler */}
      {safeInPoint !== null && safeOutPoint !== null && (
        <IoRangeStrip
          left={`${frameToPixels(safeInPoint)}px`}
          width={`${frameToPixels(safeOutPoint) - frameToPixels(safeInPoint)}px`}
          height={IO_LANE_HEIGHT}
          className="cursor-move active:cursor-move"
          onDragStart={handleRangeMouseDown}
          testId="edit-timeline-io-strip"
        />
      )}

      {/* After Effects-style green RAM Preview cache bar just below the IO lane */}
      {(cachedRanges.length > 0 || (ramPreviewActive && ramPreviewFrame !== null)) && (
        <div
          className="absolute left-0 right-0 pointer-events-none"
          style={{ top: IO_LANE_HEIGHT, height: 3, zIndex: 9 }}
          data-ram-preview-bar
        >
          {cachedRanges.map((range) => {
            const leftPx = frameToPixels(range.start)
            const rightPx = frameToPixels(range.end)
            const spanWidth = Math.max(2, rightPx - leftPx)
            return (
              <div
                key={`${range.start}-${range.end}`}
                className="absolute top-0 bottom-0 bg-emerald-500/95"
                style={{ left: `${leftPx}px`, width: `${spanWidth}px` }}
              />
            )
          })}
          {ramPreviewActive && ramPreviewFrame !== null && (
            <div
              className="absolute top-0 bottom-0 w-1 bg-amber-400"
              style={{ left: `${frameToPixels(ramPreviewFrame)}px` }}
            />
          )}
        </div>
      )}

      {/* In/Out markers (DOM - only 2 elements) */}
      <TimelineInOutMarkers />

      {/* Project markers (DOM - minimal count) */}
      <TimelineProjectMarkers />
    </div>
  )
})
