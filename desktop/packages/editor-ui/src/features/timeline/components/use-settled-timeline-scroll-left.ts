import { startTransition, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { useZoomStore } from '../stores/zoom-store'

export const EDIT_DOPESHEET_PAN_SETTLE_MS = 90
export const EDIT_DOPESHEET_PAN_REBASE_VIEWPORT_RATIO = 0.75

export interface SettledTimelineGeometry {
  scrollLeft: number
  pixelsPerSecond: number
}

export function useSettledTimelineGeometry(
  scrollContainerRef: RefObject<HTMLDivElement | null> | undefined,
  enabled: boolean,
  contentPixelsPerSecond: number,
): SettledTimelineGeometry {
  const [geometry, setGeometry] = useState<SettledTimelineGeometry>(() => ({
    scrollLeft:
      scrollContainerRef?.current?.scrollLeft ?? useTimelineViewportStore.getState().scrollLeft,
    pixelsPerSecond: contentPixelsPerSecond,
  }))
  const publishedGeometryRef = useRef(geometry)

  useLayoutEffect(() => {
    if (!enabled) return
    const container = scrollContainerRef?.current
    if (!container) return

    let settleTimeout: ReturnType<typeof setTimeout> | null = null
    let publishFrame: number | null = null

    const publish = () => {
      publishFrame = null
      const zoomState = useZoomStore.getState()
      if (zoomState.isZoomInteracting) return

      const nextGeometry = {
        scrollLeft: container.scrollLeft,
        pixelsPerSecond: zoomState.contentPixelsPerSecond,
      }
      const previousGeometry = publishedGeometryRef.current
      if (
        Math.abs(nextGeometry.scrollLeft - previousGeometry.scrollLeft) < 0.5 &&
        Math.abs(nextGeometry.pixelsPerSecond - previousGeometry.pixelsPerSecond) < 0.001
      ) {
        return
      }

      publishedGeometryRef.current = nextGeometry
      startTransition(() => setGeometry(nextGeometry))
    }

    const schedulePublishFrame = () => {
      if (publishFrame !== null) cancelAnimationFrame(publishFrame)
      publishFrame = requestAnimationFrame(publish)
    }

    const handleScroll = () => {
      const viewportWidth = container.clientWidth
      const rebaseDistance = viewportWidth * EDIT_DOPESHEET_PAN_REBASE_VIEWPORT_RATIO
      if (
        !useZoomStore.getState().isZoomInteracting &&
        viewportWidth > 0 &&
        Math.abs(container.scrollLeft - publishedGeometryRef.current.scrollLeft) >= rebaseDistance
      ) {
        publish()
      }
      if (settleTimeout !== null) clearTimeout(settleTimeout)
      settleTimeout = setTimeout(publish, EDIT_DOPESHEET_PAN_SETTLE_MS)
    }

    schedulePublishFrame()
    container.addEventListener('scroll', handleScroll, { passive: true })
    const unsubscribeZoom = useZoomStore.subscribe((state, previousState) => {
      if (previousState.isZoomInteracting && !state.isZoomInteracting) {
        schedulePublishFrame()
      }
    })
    return () => {
      container.removeEventListener('scroll', handleScroll)
      unsubscribeZoom()
      if (settleTimeout !== null) clearTimeout(settleTimeout)
      if (publishFrame !== null) cancelAnimationFrame(publishFrame)
    }
  }, [contentPixelsPerSecond, enabled, scrollContainerRef])

  return geometry
}

export function useSettledTimelineScrollLeft(
  scrollContainerRef: RefObject<HTMLDivElement | null> | undefined,
  enabled: boolean,
): number {
  const [scrollLeft, setScrollLeft] = useState(() => useTimelineViewportStore.getState().scrollLeft)
  const publishedScrollLeftRef = useRef(scrollLeft)

  useLayoutEffect(() => {
    if (!enabled) return
    const container = scrollContainerRef?.current
    if (!container) return

    let settleTimeout: ReturnType<typeof setTimeout> | null = null
    const publish = () => {
      if (settleTimeout !== null) {
        clearTimeout(settleTimeout)
        settleTimeout = null
      }
      const nextScrollLeft = container.scrollLeft
      if (Math.abs(nextScrollLeft - publishedScrollLeftRef.current) < 0.5) return
      publishedScrollLeftRef.current = nextScrollLeft
      startTransition(() => setScrollLeft(nextScrollLeft))
    }

    const handleScroll = () => {
      const viewportWidth = container.clientWidth
      const rebaseDistance = viewportWidth * EDIT_DOPESHEET_PAN_REBASE_VIEWPORT_RATIO
      if (
        viewportWidth > 0 &&
        Math.abs(container.scrollLeft - publishedScrollLeftRef.current) >= rebaseDistance
      ) {
        publish()
      }
      if (settleTimeout !== null) clearTimeout(settleTimeout)
      settleTimeout = setTimeout(publish, EDIT_DOPESHEET_PAN_SETTLE_MS)
    }

    publish()
    container.addEventListener('scroll', handleScroll, { passive: true })
    return () => {
      container.removeEventListener('scroll', handleScroll)
      if (settleTimeout !== null) clearTimeout(settleTimeout)
    }
  }, [enabled, scrollContainerRef])

  return scrollLeft
}
