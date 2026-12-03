import { useLayoutEffect, type RefObject } from 'react'
import { TIMELINE_LIVE_SCROLL_EVENT } from '@/shared/timeline/live-scroll-sync'
import { syncDopesheetLivePixelGeometry } from './dopesheet-live-pixel-geometry'

export interface UseLivePixelGeometrySyncOptions {
  syncLivePixelGeometryRef: RefObject<() => void>
  rootRef: RefObject<HTMLDivElement | null>
  timelineScrollContainerRef?: RefObject<HTMLDivElement | null>
  getTimelineLivePixelsPerSecond?: () => number
  timelinePanBaseScrollLeft?: number
  timelinePanBasePixelsPerSecond?: number
  timelinePixelsPerSecond: number
  fps: number
  itemFrom: number
  hasLinkedTimelineAxis: boolean
}

export function useLivePixelGeometrySync({
  syncLivePixelGeometryRef,
  rootRef,
  timelineScrollContainerRef,
  getTimelineLivePixelsPerSecond,
  timelinePanBaseScrollLeft,
  timelinePanBasePixelsPerSecond,
  timelinePixelsPerSecond,
  fps,
  itemFrom,
  hasLinkedTimelineAxis,
}: UseLivePixelGeometrySyncOptions): void {
  useLayoutEffect(() => {
    const scrollContainer = timelineScrollContainerRef?.current
    const root = rootRef.current
    if (!scrollContainer || !root || timelinePanBaseScrollLeft === undefined) {
      syncLivePixelGeometryRef.current = () => {}
      return
    }

    let scrollFrame: number | null = null
    const syncLiveGeometry = () => {
      const pixelsPerSecond =
        getTimelineLivePixelsPerSecond?.() ??
        timelinePanBasePixelsPerSecond ??
        timelinePixelsPerSecond
      syncDopesheetLivePixelGeometry({
        root,
        pixelsPerSecond,
        fps,
        scrollLeft: scrollContainer.scrollLeft,
        itemFrom,
        originOffset: hasLinkedTimelineAxis ? -1 : 0,
      })
    }
    const scheduleScrollSync = () => {
      if (scrollFrame !== null) return
      scrollFrame = requestAnimationFrame(() => {
        scrollFrame = null
        syncLiveGeometry()
      })
    }
    const syncLiveEvent = () => {
      if (scrollFrame !== null) {
        cancelAnimationFrame(scrollFrame)
        scrollFrame = null
      }
      syncLiveGeometry()
    }

    syncLivePixelGeometryRef.current = syncLiveGeometry
    syncLiveGeometry()
    scrollContainer.addEventListener('scroll', scheduleScrollSync, { passive: true })
    scrollContainer.addEventListener(TIMELINE_LIVE_SCROLL_EVENT, syncLiveEvent)
    return () => {
      if (scrollFrame !== null) cancelAnimationFrame(scrollFrame)
      scrollContainer.removeEventListener('scroll', scheduleScrollSync)
      scrollContainer.removeEventListener(TIMELINE_LIVE_SCROLL_EVENT, syncLiveEvent)
      syncLivePixelGeometryRef.current = () => {}
    }
  }, [
    fps,
    getTimelineLivePixelsPerSecond,
    hasLinkedTimelineAxis,
    itemFrom,
    rootRef,
    syncLivePixelGeometryRef,
    timelinePanBasePixelsPerSecond,
    timelinePanBaseScrollLeft,
    timelinePixelsPerSecond,
    timelineScrollContainerRef,
  ])
  useLayoutEffect(() => {
    syncLivePixelGeometryRef.current()
  })
}
