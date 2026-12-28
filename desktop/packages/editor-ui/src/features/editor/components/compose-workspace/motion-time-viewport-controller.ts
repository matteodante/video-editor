import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import {
  KEYFRAME_DIAMOND_RENDERED_WIDTH_PX,
  KEYFRAME_EDGE_INSET,
} from '@/features/editor/deps/timeline-motion'

export interface MotionTimeViewport {
  startFrame: number
  endFrame: number
}

type MotionViewportUpdate = (viewport: MotionTimeViewport) => MotionTimeViewport

const PLAYHEAD_EDGE_SCROLL_ZONE_PX = 48
const PLAYHEAD_EDGE_SCROLL_MAX_PX_PER_SECOND = 720

const WHEEL_VIEWPORT_SETTLE_MS = 100

export function normalizeMotionTimeViewport(
  viewport: MotionTimeViewport,
  totalFrames: number,
  roundToFrames = true,
): MotionTimeViewport {
  const contentEnd = Math.max(1, Math.round(totalFrames))
  const requestedVisibleFrames = viewport.endFrame - viewport.startFrame
  const visibleFrames = Math.max(
    Math.min(1, contentEnd),
    Math.min(
      contentEnd,
      roundToFrames ? Math.round(requestedVisibleFrames) : requestedVisibleFrames,
    ),
  )
  const maxStart = Math.max(0, contentEnd - visibleFrames)
  const requestedStartFrame = roundToFrames ? Math.round(viewport.startFrame) : viewport.startFrame
  const startFrame = Math.max(0, Math.min(maxStart, requestedStartFrame))
  return { startFrame, endFrame: startFrame + visibleFrames }
}

function getMotionTimelinePanGesture(
  event: WheelEvent,
  lockedAxis: 'x' | 'y' | null,
): { axis: 'x' | 'y'; delta: number } | null {
  if (event.ctrlKey || event.metaKey || event.altKey) return null
  if (event.deltaX === 0 && event.deltaY === 0) return null
  const axis = lockedAxis ?? (Math.abs(event.deltaX) > Math.abs(event.deltaY) ? 'x' : 'y')
  return { axis, delta: axis === 'x' ? event.deltaX : event.deltaY }
}

function getMotionPlayheadEdgeScrollVelocity(
  clientX: number,
  bounds: Pick<DOMRect, 'left' | 'right'>,
): number {
  const leftDepth = PLAYHEAD_EDGE_SCROLL_ZONE_PX - (clientX - bounds.left)
  if (leftDepth > 0) {
    return (
      -PLAYHEAD_EDGE_SCROLL_MAX_PX_PER_SECOND *
      Math.min(1, leftDepth / PLAYHEAD_EDGE_SCROLL_ZONE_PX)
    )
  }
  const rightDepth = PLAYHEAD_EDGE_SCROLL_ZONE_PX - (bounds.right - clientX)
  if (rightDepth > 0) {
    return (
      PLAYHEAD_EDGE_SCROLL_MAX_PX_PER_SECOND *
      Math.min(1, rightDepth / PLAYHEAD_EDGE_SCROLL_ZONE_PX)
    )
  }
  return 0
}

function panMotionTimeViewport(
  viewport: MotionTimeViewport,
  panPixels: number,
  timelineWidth: number,
  totalFrames: number,
): MotionTimeViewport {
  const currentRange = Math.max(1, viewport.endFrame - viewport.startFrame)
  const deltaFrames = (panPixels / Math.max(1, timelineWidth)) * currentRange
  return normalizeMotionTimeViewport(
    {
      startFrame: viewport.startFrame + deltaFrames,
      endFrame: viewport.endFrame + deltaFrames,
    },
    totalFrames,
    false,
  )
}

export interface MotionScrubPanStep {
  viewport: MotionTimeViewport
  clock: number | null
  panning: boolean
}

export function advanceMotionScrubPan(input: {
  viewport: MotionTimeViewport
  clientX: number
  bounds: Pick<DOMRect, 'left' | 'right' | 'width'>
  compositionEndFrame: number | null
  durationInFrames: number
  previousTimestamp: number | null
  timestamp: number
}): MotionScrubPanStep {
  const { viewport, clientX, bounds, compositionEndFrame, durationInFrames } = input
  const pannedViewport = resolveMotionScrubViewport({
    viewport,
    clientX,
    bounds,
    totalFrames: compositionEndFrame ?? durationInFrames,
    previousTimestamp: input.previousTimestamp,
    timestamp: input.timestamp,
  })
  if (!pannedViewport) return { viewport, clock: null, panning: false }
  const panning =
    pannedViewport.startFrame !== viewport.startFrame ||
    pannedViewport.endFrame !== viewport.endFrame
  return {
    viewport: panning ? pannedViewport : viewport,
    clock: input.timestamp,
    panning,
  }
}

export interface MotionScrubFramePaint {
  frame: number | null
  viewport: MotionTimeViewport | null
  progress: number | undefined
}

export function resolveMotionScrubFramePaint(input: {
  frame: number | null
  latestFrame: number | null
  viewport: MotionTimeViewport
  committedViewport: MotionTimeViewport
  clientX: number
  bounds: Pick<DOMRect, 'left' | 'width'>
}): MotionScrubFramePaint {
  const publishes = input.frame !== null && input.frame !== input.latestFrame
  const locksViewport = input.viewport !== input.committedViewport
  return {
    frame: publishes ? input.frame : null,
    viewport: locksViewport ? input.viewport : null,
    progress:
      locksViewport && input.bounds.width > 0
        ? (input.clientX - input.bounds.left) / input.bounds.width
        : undefined,
  }
}

function clampMotionScrubEdge(
  viewport: MotionTimeViewport,
  velocity: number,
  totalFrames: number,
  visibleRange: number,
): MotionTimeViewport {
  const boundaryVisibleRange =
    Math.abs(visibleRange - Math.round(visibleRange)) < 1e-9
      ? Math.round(visibleRange)
      : visibleRange
  if (velocity < 0 && viewport.startFrame <= Number.EPSILON * totalFrames * 4) {
    return { startFrame: 0, endFrame: boundaryVisibleRange }
  }
  if (velocity > 0 && totalFrames - viewport.endFrame <= Number.EPSILON * totalFrames * 4) {
    return { startFrame: Math.max(0, totalFrames - boundaryVisibleRange), endFrame: totalFrames }
  }
  return viewport
}

function resolveMotionScrubViewport(input: {
  viewport: MotionTimeViewport
  clientX: number
  bounds: Pick<DOMRect, 'left' | 'right' | 'width'>
  totalFrames: number
  previousTimestamp: number | null
  timestamp: number
}): MotionTimeViewport | null {
  const { viewport, clientX, bounds, totalFrames, previousTimestamp, timestamp } = input
  const visibleRange = Math.max(1, viewport.endFrame - viewport.startFrame)
  const velocity =
    visibleRange < totalFrames ? getMotionPlayheadEdgeScrollVelocity(clientX, bounds) : 0
  if (velocity === 0 || bounds.width <= 0) return null

  const elapsedSeconds =
    Math.min(32, Math.max(0, timestamp - (previousTimestamp ?? timestamp - 1000 / 60))) / 1000
  return clampMotionScrubEdge(
    panMotionTimeViewport(viewport, velocity * elapsedSeconds, bounds.width, totalFrames),
    velocity,
    totalFrames,
    visibleRange,
  )
}

function zoomMotionTimeViewport(
  viewport: MotionTimeViewport,
  pivotRatio: number,
  zoomFactor: number,
  totalFrames: number,
  minVisibleFrames = 1,
): MotionTimeViewport {
  const currentRange = Math.max(1, viewport.endFrame - viewport.startFrame)
  const pivotFrame = viewport.startFrame + pivotRatio * currentRange
  const nextRange = Math.max(
    Math.min(totalFrames, Math.max(1, Math.round(minVisibleFrames))),
    Math.min(totalFrames, Math.round(currentRange * zoomFactor)),
  )
  return normalizeMotionTimeViewport(
    {
      startFrame: pivotFrame - pivotRatio * nextRange,
      endFrame: pivotFrame + (1 - pivotRatio) * nextRange,
    },
    totalFrames,
  )
}

export function formatFrameTime(frame: number, fps: number): string {
  return formatTimecodeCompact(Math.max(0, Math.round(frame)), Math.max(1, fps))
}

export interface MotionTimeViewportControllerDeps {
  layerColumnWidth: number
  getLayerColumnWidth?: () => number
  getDurationInFrames: () => number
  getTimeViewport: () => MotionTimeViewport
  preparePreview: () => void
  previewViewport: (viewport: MotionTimeViewport) => void
  commitViewport: (viewport: MotionTimeViewport, roundToFrames?: boolean) => void
  getScrollArea: () => HTMLElement | null
  getRulerSurface?: () => HTMLElement | null
}

type WheelNavigation =
  | { kind: 'ignore' }
  | { kind: 'consume' }
  | { kind: 'vertical'; scrollDelta: number }
  | { kind: 'pan'; axis: 'x' | 'y'; delta: number; timelineWidth: number }
  | { kind: 'zoom'; pivotRatio: number; zoomFactor: number; timelineWidth: number; minVisibleFrames: number }

function resolveTimelinePane(
  event: WheelEvent,
  scrollArea: HTMLElement,
  layerColumnWidth: number,
  rulerSurface?: HTMLElement | null,
): { timelineLeft: number; timelineWidth: number; isTimelinePane: boolean } {
  const scrollRect = scrollArea.getBoundingClientRect()
  const ruler =
    rulerSurface ?? scrollArea.querySelector<HTMLElement>('[data-motion-ruler-surface]')
  const rulerRect = ruler?.getBoundingClientRect()
  if (rulerRect && rulerRect.width > 0) {
    const visibleTimelineLeft =
      scrollRect.width > 0 ? Math.max(scrollRect.left, rulerRect.left) : rulerRect.left
    return {
      timelineLeft: rulerRect.left,
      timelineWidth: Math.max(1, rulerRect.width),
      isTimelinePane: event.clientX >= visibleTimelineLeft,
    }
  }
  const scrollLeft = scrollArea.scrollLeft || 0
  const contentWidth = Math.max(
    scrollArea.scrollWidth || 0,
    scrollArea.clientWidth || 0,
    scrollRect.width,
  )
  const timelineLeft = scrollRect.left + layerColumnWidth - scrollLeft
  const timelineWidth = Math.max(1, contentWidth - layerColumnWidth)
  const visibleTimelineLeft =
    scrollRect.width > 0 ? Math.max(scrollRect.left, timelineLeft) : timelineLeft
  return {
    timelineLeft,
    timelineWidth,
    isTimelinePane: event.clientX >= visibleTimelineLeft,
  }
}

function resolveZoomNavigation(
  event: WheelEvent,
  timelineLeft: number,
  timelineWidth: number,
  durationInFrames: number,
): WheelNavigation {
  if (event.deltaY === 0) return { kind: 'consume' }
  return {
    kind: 'zoom',
    pivotRatio: Math.max(0, Math.min(1, (event.clientX - timelineLeft) / timelineWidth)),
    zoomFactor: event.deltaY > 0 ? 1.25 : 0.8,
    timelineWidth,
    minVisibleFrames: Math.min(
      durationInFrames,
      Math.max(
        1,
        Math.ceil(
          Math.max(1, timelineWidth - KEYFRAME_EDGE_INSET * 2) /
            KEYFRAME_DIAMOND_RENDERED_WIDTH_PX,
        ),
      ),
    ),
  }
}

function resolveWheelNavigation(input: {
  event: WheelEvent
  panAxis: 'x' | 'y' | null
  scrollArea: HTMLElement
  rulerSurface?: HTMLElement | null
  layerColumnWidth: number
  durationInFrames: number
}): WheelNavigation {
  const { event, panAxis, scrollArea, rulerSurface, layerColumnWidth, durationInFrames } = input
  const isZoomGesture = event.ctrlKey || event.metaKey
  const isVerticalScrollGesture = event.altKey && !isZoomGesture
  const panGesture = getMotionTimelinePanGesture(event, panAxis)
  if (!isZoomGesture && !isVerticalScrollGesture && panGesture === null) return { kind: 'ignore' }
  if (isVerticalScrollGesture) return { kind: 'vertical', scrollDelta: event.deltaY || event.deltaX }
  const pane = resolveTimelinePane(event, scrollArea, layerColumnWidth, rulerSurface)
  if (!pane.isTimelinePane) return { kind: 'consume' }
  if (panGesture !== null) {
    return {
      kind: 'pan',
      axis: panGesture.axis,
      delta: panGesture.delta,
      timelineWidth: pane.timelineWidth,
    }
  }
  return resolveZoomNavigation(event, pane.timelineLeft, pane.timelineWidth, durationInFrames)
}

export interface MotionTimeViewportController {
  cancel: () => void
  prepareNavigatorPreview: () => void
  attach: (root: HTMLElement) => () => void
}

export function createMotionTimeViewportController(
  deps: MotionTimeViewportControllerDeps,
): MotionTimeViewportController {
  let queuedViewport: MotionTimeViewport | null = null
  let animationFrame: number | null = null
  let settleTimer: number | null = null
  let panAxis: 'x' | 'y' | null = null

  const cancel = (): void => {
    if (settleTimer !== null) {
      window.clearTimeout(settleTimer)
      settleTimer = null
    }
    if (animationFrame !== null) {
      cancelAnimationFrame(animationFrame)
      animationFrame = null
    }
    queuedViewport = null
    panAxis = null
  }

  const queue = (update: MotionViewportUpdate): void => {
    if (!queuedViewport) deps.preparePreview()
    const durationInFrames = deps.getDurationInFrames()
    const nextViewport = update(queuedViewport ?? deps.getTimeViewport())
    queuedViewport = nextViewport

    if (animationFrame === null) {
      animationFrame = requestAnimationFrame(() => {
        animationFrame = null
        const pendingViewport = queuedViewport
        if (pendingViewport) {
          deps.previewViewport(normalizeMotionTimeViewport(pendingViewport, durationInFrames, false))
        }
      })
    }
    if (settleTimer !== null) {
      window.clearTimeout(settleTimer)
    }
    settleTimer = window.setTimeout(() => {
      settleTimer = null
      if (animationFrame !== null) {
        cancelAnimationFrame(animationFrame)
        animationFrame = null
      }
      const finalViewport = queuedViewport
      if (finalViewport) {
        const normalizedFinalViewport = normalizeMotionTimeViewport(
          finalViewport,
          durationInFrames,
          false,
        )
        deps.previewViewport(normalizedFinalViewport)
        queuedViewport = null
        deps.commitViewport(normalizedFinalViewport, false)
      } else {
        queuedViewport = null
      }
      panAxis = null
    }, WHEEL_VIEWPORT_SETTLE_MS)
  }

  const prepareNavigatorPreview = (): void => {
    cancel()
    deps.preparePreview()
  }

  const handleWheel = (event: WheelEvent): void => {
    const scrollArea = deps.getScrollArea()
    if (!scrollArea) return
    const durationInFrames = deps.getDurationInFrames()
    const navigation = resolveWheelNavigation({
      event,
      panAxis,
      scrollArea,
      rulerSurface: deps.getRulerSurface?.() ?? null,
      layerColumnWidth: deps.getLayerColumnWidth?.() ?? deps.layerColumnWidth,
      durationInFrames,
    })
    if (navigation.kind === 'ignore') return
    event.preventDefault()
    event.stopPropagation()
    if (navigation.kind === 'consume') return
    if (navigation.kind === 'vertical') {
      panAxis = null
      scrollArea.scrollTop += navigation.scrollDelta
      return
    }
    panAxis = navigation.kind === 'pan' ? navigation.axis : null
    queue((current) =>
      navigation.kind === 'pan'
        ? panMotionTimeViewport(current, navigation.delta, navigation.timelineWidth, durationInFrames)
        : zoomMotionTimeViewport(
            current,
            navigation.pivotRatio,
            navigation.zoomFactor,
            durationInFrames,
            navigation.minVisibleFrames,
          ),
    )
  }

  const attach = (root: HTMLElement): (() => void) => {
    root.addEventListener('wheel', handleWheel, { capture: true, passive: false })
    return () => {
      root.removeEventListener('wheel', handleWheel, { capture: true })
    }
  }

  return { cancel, prepareNavigatorPreview, attach }
}

export function resolveMotionFrameFromClientX(input: {
  clientX: number
  bounds: Pick<DOMRect, 'left' | 'width'>
  viewport: MotionTimeViewport
  maxFrame: number
}): number | null {
  const { clientX, bounds, viewport, maxFrame } = input
  if (bounds.width <= 0) return null
  const frameRange = Math.max(1, viewport.endFrame - viewport.startFrame)
  return Math.max(
    0,
    Math.min(
      maxFrame - 1,
      Math.round(viewport.startFrame + ((clientX - bounds.left) / bounds.width) * frameRange),
    ),
  )
}

export interface MotionScrubRelease {
  frame: number | null
  viewport: MotionTimeViewport | null
}

export function resolveMotionScrubReleaseBounds(input: {
  cancelled: boolean
  surface: HTMLElement | null
}): Pick<DOMRect, 'left' | 'width'> | null {
  if (input.cancelled || !input.surface) return null
  return input.surface.getBoundingClientRect()
}

export function resolveMotionScrubRelease(input: {
  clientX: number
  bounds: Pick<DOMRect, 'left' | 'width'> | null
  viewport: MotionTimeViewport
  committedViewport: MotionTimeViewport
  compositionEndFrame: number | null
  durationInFrames: number
  latestFrame: number | null
}): MotionScrubRelease {
  const { clientX, bounds, viewport, committedViewport, latestFrame } = input
  const pointerFrame = bounds
    ? resolveMotionFrameFromClientX({
        clientX,
        bounds,
        viewport,
        maxFrame: input.compositionEndFrame ?? input.durationInFrames,
      })
    : null
  const viewportChanged =
    committedViewport.startFrame !== viewport.startFrame ||
    committedViewport.endFrame !== viewport.endFrame
  return {
    frame: pointerFrame ?? latestFrame,
    viewport: viewportChanged ? viewport : null,
  }
}
