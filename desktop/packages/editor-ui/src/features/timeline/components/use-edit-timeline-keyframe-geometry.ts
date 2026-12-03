import { useCallback, useMemo, type RefObject } from 'react'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { useZoomStore } from '../stores/zoom-store'
import { notifyTimelineLiveScroll } from '@/shared/timeline/live-scroll-sync'
import { getContentBoundedEdgeScrollLeft } from '../utils/timeline-layout'
import { useSettledTimelineGeometry } from './use-settled-timeline-scroll-left'
import type { KeyframeEditorSurface } from './keyframe-graph-panel-model'
import type { TimelineItem } from '@/types/timeline'

interface EditTimelineKeyframeGeometryParams {
  timelineScrollContainerRef: RefObject<HTMLDivElement | null> | undefined
  surface: KeyframeEditorSurface
  isOpen: boolean
  maxItemEndFrame: number
  selectedItemForEditor: TimelineItem | null
}

export function useEditTimelineKeyframeGeometry({
  timelineScrollContainerRef,
  surface,
  isOpen,
  maxItemEndFrame,
  selectedItemForEditor,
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
      !selectedItemForEditor ||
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
      startFrame: startGlobalFrame - selectedItemForEditor.from,
      endFrame: endGlobalFrame - selectedItemForEditor.from,
    }
  }, [
    editTimelineFps,
    editTimelinePixelsPerSecond,
    editTimelineScrollLeft,
    editTimelineViewportWidth,
    selectedItemForEditor,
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

  return {
    editTimelineViewportWidth,
    editTimelineFps,
    editTimelineScrollLeft,
    editTimelinePixelsPerSecond,
    editTimelineFrameViewport,
    editTimelineGlobalFrameToPixels,
    getEditTimelineLivePixelsPerSecond,
    handleEditTimelineEdgeScroll,
  }
}
