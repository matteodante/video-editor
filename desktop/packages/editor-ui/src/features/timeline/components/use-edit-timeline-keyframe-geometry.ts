import { useCallback, useMemo, type RefObject } from 'react'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { useZoomStore } from '../stores/zoom-store'
import { ZOOM_MIN } from '../constants'
import { notifyTimelineLiveScroll } from '@/shared/timeline/live-scroll-sync'
import { getContentBoundedEdgeScrollLeft } from '../utils/timeline-layout'
import { useSettledTimelineGeometry } from './use-settled-timeline-scroll-left'
import type { KeyframeEditorSurface } from './keyframe-graph-panel-model'
import type { KeyframeOwner } from './keyframe-owner'

const EDIT_KEYFRAME_MAX_ZOOM_LEVEL = 50

interface EditTimelineKeyframeGeometryParams {
  timelineScrollContainerRef: RefObject<HTMLDivElement | null> | undefined
  surface: KeyframeEditorSurface
  isOpen: boolean
  maxItemEndFrame: number
  owner: KeyframeOwner | null
}

export function useEditTimelineKeyframeGeometry({
  timelineScrollContainerRef,
  surface,
  isOpen,
  maxItemEndFrame,
  owner,
}: EditTimelineKeyframeGeometryParams) {
  const editTimelineViewportWidth = useTimelineViewportStore((state) => state.viewportWidth)
  const editTimelineContentPixelsPerSecond = useZoomStore((state) => state.contentPixelsPerSecond)
  const editTimelineFps = useTimelineSettingsStore((state) => state.fps)
  const editTimelineGeometry = useSettledTimelineGeometry(
    timelineScrollContainerRef,
    surface === 'edit' && isOpen,
    editTimelineContentPixelsPerSecond,
  )
  const editTimelineScrollLeft = editTimelineGeometry.scrollLeft
  const editTimelinePixelsPerSecond = editTimelineGeometry.pixelsPerSecond
  const editTimelineFrameViewport = useMemo(() => {
    if (
      surface !== 'edit' ||
      !owner ||
      editTimelineViewportWidth <= 0 ||
      editTimelinePixelsPerSecond <= 0
    ) {
      return undefined
    }
    const startGlobalFrame =
      (editTimelineScrollLeft / editTimelinePixelsPerSecond) * editTimelineFps
    const endGlobalFrame =
      ((editTimelineScrollLeft + editTimelineViewportWidth) / editTimelinePixelsPerSecond) *
      editTimelineFps
    return {
      startFrame: startGlobalFrame - owner.from,
      endFrame: endGlobalFrame - owner.from,
    }
  }, [
    editTimelineFps,
    editTimelinePixelsPerSecond,
    editTimelineScrollLeft,
    editTimelineViewportWidth,
    owner,
    surface,
  ])
  const editTimelineGlobalFrameToPixels = useCallback(
    (globalFrame: number) => {
      const pixelsPerSecond = timelineScrollContainerRef?.current
        ? useZoomStore.getState().pixelsPerSecond
        : editTimelinePixelsPerSecond
      const scrollLeft =
        timelineScrollContainerRef?.current?.scrollLeft ??
        useTimelineViewportStore.getState().scrollLeft
      return Math.round((globalFrame / editTimelineFps) * pixelsPerSecond) - scrollLeft
    },
    [editTimelineFps, editTimelinePixelsPerSecond, timelineScrollContainerRef],
  )
  const getEditTimelineLivePixelsPerSecond = useCallback(
    () => useZoomStore.getState().pixelsPerSecond,
    [],
  )
  const handleEditTimelineEdgeScroll = useCallback(
    (deltaPixels: number) => {
      if (surface !== 'edit') return 0
      const container = timelineScrollContainerRef?.current
      if (!container) return 0

      const previousScrollLeft = container.scrollLeft
      const pixelsPerSecond = useZoomStore.getState().pixelsPerSecond
      const viewportWidth = useTimelineViewportStore.getState().viewportWidth
      const contentDuration = Math.max(maxItemEndFrame / editTimelineFps, 10)
      container.scrollLeft = getContentBoundedEdgeScrollLeft({
        contentWidth: contentDuration * pixelsPerSecond,
        viewportWidth,
        scrollLeft: previousScrollLeft,
        deltaPixels,
      })
      const nextScrollLeft = container.scrollLeft
      const appliedPixels = nextScrollLeft - previousScrollLeft
      if (appliedPixels !== 0) {
        notifyTimelineLiveScroll(container)
        const timelineViewport = useTimelineViewportStore.getState()
        timelineViewport.setViewportImmediate({
          scrollLeft: nextScrollLeft,
          scrollTop: timelineViewport.scrollTop,
          viewportWidth: timelineViewport.viewportWidth,
          viewportHeight: timelineViewport.viewportHeight,
        })
      }
      return appliedPixels
    },
    [editTimelineFps, maxItemEndFrame, surface, timelineScrollContainerRef],
  )

  const handleEditTimelineFrameViewportChange = useCallback(
    (nextViewport: { startFrame: number; endFrame: number }) => {
      if (surface !== 'edit' || !owner) return
      const viewportWidth =
        timelineScrollContainerRef?.current?.clientWidth ||
        useTimelineViewportStore.getState().viewportWidth ||
        editTimelineViewportWidth
      if (viewportWidth <= 0) return

      const safeFps = editTimelineFps > 0 ? editTimelineFps : 30
      const visibleFrames = Math.max(1, nextViewport.endFrame - nextViewport.startFrame)
      const visibleSeconds = visibleFrames / safeFps
      const targetPps = viewportWidth / visibleSeconds
      const targetLevel = Math.max(
        ZOOM_MIN,
        Math.min(EDIT_KEYFRAME_MAX_ZOOM_LEVEL, targetPps / 100),
      )

      const zoomStore = useZoomStore.getState()
      zoomStore.setZoomLevelSynchronized(targetLevel)

      const appliedPps = useZoomStore.getState().pixelsPerSecond
      const globalStartFrame = Math.max(0, nextViewport.startFrame + owner.from)
      const targetScrollLeft = Math.max(0, Math.round((globalStartFrame / safeFps) * appliedPps))

      const applyScroll = () => {
        const container = timelineScrollContainerRef?.current
        if (container) {
          container.scrollLeft = targetScrollLeft
          notifyTimelineLiveScroll(container)
        }
        const timelineViewport = useTimelineViewportStore.getState()
        timelineViewport.setViewportImmediate({
          scrollLeft: container ? container.scrollLeft : targetScrollLeft,
          scrollTop: timelineViewport.scrollTop,
          viewportWidth: container?.clientWidth || timelineViewport.viewportWidth,
          viewportHeight: container?.clientHeight || timelineViewport.viewportHeight,
        })
      }

      applyScroll()
      if (typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(applyScroll)
      }
    },
    [editTimelineFps, editTimelineViewportWidth, owner, surface, timelineScrollContainerRef],
  )

  return {
    editTimelineViewportWidth,
    editTimelineFps,
    editTimelineScrollLeft,
    editTimelinePixelsPerSecond,
    editTimelineFrameViewport,
    editTimelineGlobalFrameToPixels,
    getEditTimelineLivePixelsPerSecond,
    handleEditTimelineEdgeScroll,
    handleEditTimelineFrameViewportChange,
  }
}
