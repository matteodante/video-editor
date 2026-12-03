import { useCallback, useLayoutEffect, useRef, useSyncExternalStore } from 'react'
import { useShallow } from 'zustand/react/shallow'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { useZoomStore } from '../stores/zoom-store'

export const CLIP_VISIBILITY_PREFETCH_MARGIN_PX = 600
const RATIO_EPSILON = 0.002
const subscribeToNothing = () => () => {}
const getNullZoomSnapshot = () => null
const subscribeToZoom = (onStoreChange: () => void) => useZoomStore.subscribe(onStoreChange)
const getStandaloneZoomSnapshot = () => {
  const state = useZoomStore.getState()
  return state.isZoomInteracting ? Number.NaN : state.contentPixelsPerSecond
}

export interface ClipVisibilityState {
  isVisible: boolean
  visibleStartRatio: number
  visibleEndRatio: number
}

export function useClipVisibility(
  clipLeftPx: number,
  clipWidthPx: number,
  geometryPixelsPerSecond?: number,
): ClipVisibilityState {
  const committedVisibilityRef = useRef<ClipVisibilityState>(
    computeVisibility(useTimelineViewportStore.getState(), clipLeftPx, clipWidthPx),
  )

  useSyncExternalStore(
    geometryPixelsPerSecond === undefined ? subscribeToZoom : subscribeToNothing,
    geometryPixelsPerSecond === undefined ? getStandaloneZoomSnapshot : getNullZoomSnapshot,
    geometryPixelsPerSecond === undefined ? getStandaloneZoomSnapshot : getNullZoomSnapshot,
  )

  const visibility = useTimelineViewportStore(
    useShallow(
      useCallback(
        (viewport) => {
          const zoom = useZoomStore.getState()
          const bridgedGeometryIsCurrent =
            geometryPixelsPerSecond === undefined ||
            Math.abs(geometryPixelsPerSecond - zoom.contentPixelsPerSecond) < 0.001

          if (zoom.isZoomInteracting || !bridgedGeometryIsCurrent) {
            return committedVisibilityRef.current
          }

          const next = computeVisibility(viewport, clipLeftPx, clipWidthPx)
          const previous = committedVisibilityRef.current
          if (
            previous.isVisible === next.isVisible &&
            Math.abs(previous.visibleStartRatio - next.visibleStartRatio) < RATIO_EPSILON &&
            Math.abs(previous.visibleEndRatio - next.visibleEndRatio) < RATIO_EPSILON
          ) {
            return previous
          }

          return next
        },
        [clipLeftPx, clipWidthPx, geometryPixelsPerSecond],
      ),
    ),
  )

  useLayoutEffect(() => {
    committedVisibilityRef.current = visibility
  }, [visibility])

  return visibility
}

interface TimelineViewportSnapshot {
  scrollLeft: number
  scrollTop: number
  viewportWidth: number
  viewportHeight: number
}

function computeVisibility(
  viewport: TimelineViewportSnapshot,
  clipLeftPx: number,
  clipWidthPx: number,
  prefetchMarginPx = CLIP_VISIBILITY_PREFETCH_MARGIN_PX,
): ClipVisibilityState {
  if (clipWidthPx <= 0 || viewport.viewportWidth <= 0) {
    return {
      isVisible: false,
      visibleStartRatio: 0,
      visibleEndRatio: 1,
    }
  }

  const viewLeft = viewport.scrollLeft - prefetchMarginPx
  const viewRight = viewport.scrollLeft + viewport.viewportWidth + prefetchMarginPx
  const clipRightPx = clipLeftPx + clipWidthPx

  const overlapLeft = Math.max(clipLeftPx, viewLeft)
  const overlapRight = Math.min(clipRightPx, viewRight)
  const isVisible = overlapRight > overlapLeft

  if (!isVisible) {
    return {
      isVisible: false,
      visibleStartRatio: 0,
      visibleEndRatio: 1,
    }
  }

  const startRatio = Math.max(0, Math.min(1, (overlapLeft - clipLeftPx) / clipWidthPx))
  const endRatio = Math.max(startRatio, Math.min(1, (overlapRight - clipLeftPx) / clipWidthPx))

  return {
    isVisible: true,
    visibleStartRatio: startRatio,
    visibleEndRatio: endRatio,
  }
}
