import { useEffect, useLayoutEffect, useRef, useState, memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { TimelineHeader } from './timeline-header'
import { TimelineContent } from './timeline-content'
import { TimelineNavigator } from './timeline-navigator'
import { TrackHeader } from './track-header'
import { TransitionDragTooltip } from './transition-drag-tooltip'
import { FirstTrackRowFrame, TrackRowFrame, TrackSectionDivider } from './track-row-frame'
import { useTimelineTracks } from '../hooks/use-timeline-tracks'
import { useItemsStore } from '../stores/items-store'
import { useInsertedLayer } from '@/shared/timeline/inserted-layer'
import { frameToPixelsNow } from '../utils/zoom-conversions'
import { useSelectionStore } from '@/shared/state/selection'
import { useEditorStore } from '@/shared/state/editor'
import { closeAllGapsOnTrack, setTracks } from '../stores/actions'
import { useSettingsStore } from '@/features/timeline/deps/settings'

import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui/dropdown-menu'
import { Plus, Minus, Rows4, Rows3, Rows2, Check, Video, AudioLines } from 'lucide-react'
import { CompositionBreadcrumbs } from './composition-breadcrumbs'
import { SequenceTabs } from './sequence-tabs'
import { useCompositionNavigationStore } from '../stores/composition-navigation-store'
import {
  trackDropIndexRef,
  trackDragOffsetRef,
  trackDragJustDroppedRef,
} from '../hooks/use-track-drag'
import { createClassicTrack, getAdjacentTrackOrder, getTrackKind } from '../utils/classic-tracks'
import { getEmptyTrackIdsForRemoval, getRemovableTrackIds } from '../utils/track-removal'
import { resolveEffectiveTrackStates } from '../utils/group-utils'
import { EDITOR_LAYOUT_CSS_VALUES, getEditorLayout, INSPECTOR_OPEN_MS } from '@/config/editor-layout'
import { useTrackHeightResize } from '../hooks/use-track-height-resize'
import { resizeTracksOfKindByDelta } from '../utils/track-resize'
import {
  applyTrackSizePreset,
  commitTrackHeights,
  refreshTrackHeights,
} from '../stores/actions/track-height-actions'
import { setAutoFitPaneHeights } from '../utils/track-heights'
import { useZoomStore } from '../stores/zoom-store'
import { computeWheelZoomStep, ZOOM_MIN } from '../constants'
import {
  clampSectionDividerPosition,
  getBottomAnchoredSectionScrollTop,
  getTrackSectionLayout,
} from '../utils/track-resize'
import { clearMediaDragData } from '@/features/timeline/deps/media-library-resolver'
import { useNewTrackZonePreviewStore } from '../stores/new-track-zone-preview-store'
import { useTrackDropPreviewStore } from '../stores/track-drop-preview-store'
import { clearAllTimelineDropPreviewOwners } from '../utils/drop-preview-owner'
import {
  isDragEventOverTimelineDropTarget,
  isExternalTimelineDragEvent,
} from '../utils/timeline-external-drag'
import { getDefaultActiveTrackId } from '../utils/default-active-track'
import { KeyframeGraphPanel } from './keyframe-graph-panel'
import { ReplaceMediaDialog } from './replace-media-dialog'
import { SpeedCurvePanel, useSpeedCurvePanelStore } from '@/studio/speed/panel'
import { createRafCoalescedCallback } from '../utils/raf-coalesced-callback'


const TRACK_SIZE_OPTIONS = [
  { id: 'compact', icon: Rows4, labelKey: 'timeline.trackSize.compact' },
  { id: 'medium', icon: Rows3, labelKey: 'timeline.trackSize.medium' },
  { id: 'large', icon: Rows2, labelKey: 'timeline.trackSize.large' },
] as const

interface TimelineProps {
  duration: number
}

export const Timeline = memo(function Timeline({ duration }: TimelineProps) {
  const { t } = useTranslation()
  const editorDensity = useSettingsStore((s) => s.editorDensity)
  const editorLayout = getEditorLayout(editorDensity)
  const {
    tracks,
    addTrack,
    removeTracks,
    toggleTrackDisabled,
    toggleTrackLock,
    toggleTrackSyncLock,
    toggleTrackSolo,
  } = useTimelineTracks()
  const activeTrackId = useSelectionStore((s) => s.activeTrackId)
  const selectedTrackIds = useSelectionStore((s) => s.selectedTrackIds)
  const setActiveTrack = useSelectionStore((s) => s.setActiveTrack)
  const toggleTrackSelection = useSelectionStore((s) => s.toggleTrackSelection)
  const selectTracks = useSelectionStore((s) => s.selectTracks)
  const selectedTrackIdsSet = useMemo(() => new Set(selectedTrackIds), [selectedTrackIds])

  const visibleTracks = tracks
  const deletableTrackIds = useMemo(() => {
    const layers = resolveEffectiveTrackStates(tracks)
    return new Set(layers.filter((t) => layers.length > 1 && !t.locked).map((t) => t.id))
  }, [tracks])
  const canDeleteEmptyTracks = useItemsStore(
    (s) => s.tracks.some((t) => deletableTrackIds.has(t.id) && !s.itemsByTrackId[t.id]?.length),
  )
  const removableTrackIds = useMemo(
    () => getRemovableTrackIds(tracks, selectedTrackIds.length ? selectedTrackIds : activeTrackId ? [activeTrackId] : []),
    [tracks, selectedTrackIds, activeTrackId],
  )
  const videoTracks = useMemo(
    () => visibleTracks.filter((track) => getTrackKind(track) === 'video'),
    [visibleTracks],
  )
  const audioTracks = useMemo(
    () => visibleTracks.filter((track) => getTrackKind(track) === 'audio'),
    [visibleTracks],
  )
  const keyframePanelOpen = useSelectionStore((s) => s.editKeyframePanelOpen)
  const setKeyframePanelOpen = useSelectionStore((s) => s.setEditKeyframePanelOpen)
  const speedCurveItemId = useSpeedCurvePanelStore((s) => s.itemId)
  const closeSpeedCurvePanel = useSpeedCurvePanelStore((s) => s.close)
  const hasTrackSections = videoTracks.length > 0 && audioTracks.length > 0

  const trackHeadersViewportRef = useRef<HTMLDivElement>(null)
  const trackHeadersRootRef = useRef<HTMLDivElement>(null)
  const timelineContentRef = useRef<HTMLDivElement>(null)
  const allTrackHeadersScrollRef = useRef<HTMLDivElement>(null)
  const videoTrackHeadersScrollRef = useRef<HTMLDivElement>(null)
  const audioTrackHeadersScrollRef = useRef<HTMLDivElement>(null)
  const allTrackContentScrollRef = useRef<HTMLDivElement>(null)
  const videoTrackContentScrollRef = useRef<HTMLDivElement>(null)
  const audioTrackContentScrollRef = useRef<HTMLDivElement>(null)
  const sectionDividerDragRef = useRef<{ startY: number; startDividerPosition: number } | null>(
    null,
  )

  const [zoomHandlers, setZoomHandlers] = useState<{
    handleZoomChange: (newZoom: number) => void
    handleZoomIn: () => void
    handleZoomOut: () => void
    handleZoomToFit: () => void
  } | null>(null)
  const [trackRowsViewportHeight, setTrackRowsViewportHeight] = useState(0)
  const [sectionDividerPosition, setSectionDividerPosition] = useState<number | null>(
    () => useSettingsStore.getState().timelineSectionDividerPosition,
  )

  const trackSizePreset = useEditorStore((s) => s.trackSizePreset)
  const setTimelineTracks = setTracks

  useEffect(() => {
    const clearExternalDropPreviews = () => {
      clearAllTimelineDropPreviewOwners()
      useTrackDropPreviewStore.getState().clearGhostPreviews()
      useNewTrackZonePreviewStore.getState().clearGhostPreviews()
    }

    const handleDragEnd = () => {
      clearExternalDropPreviews()
      clearMediaDragData()
    }
    const handleDragOver = (event: DragEvent) => {
      if (!isExternalTimelineDragEvent(event) || isDragEventOverTimelineDropTarget(event)) {
        return
      }

      clearExternalDropPreviews()
    }
    const handleDrop = () => {
      window.setTimeout(() => {
        clearExternalDropPreviews()
        clearMediaDragData()
      }, 0)
    }
    const handleBlur = () => {
      clearExternalDropPreviews()
      clearMediaDragData()
    }

    document.addEventListener('dragenter', handleDragOver, true)
    document.addEventListener('dragover', handleDragOver, true)
    window.addEventListener('dragend', handleDragEnd, true)
    document.addEventListener('drop', handleDrop, true)
    window.addEventListener('blur', handleBlur)
    return () => {
      document.removeEventListener('dragenter', handleDragOver, true)
      document.removeEventListener('dragover', handleDragOver, true)
      window.removeEventListener('dragend', handleDragEnd, true)
      document.removeEventListener('drop', handleDrop, true)
      window.removeEventListener('blur', handleBlur)
    }
  }, [])

  const [dropIndicatorIndex, setDropIndicatorIndex] = useState(-1)

  const isTrackDragging = useSelectionStore(
    (s) =>
      (s.dragState?.isDragging &&
        s.dragState.draggedTrackIds &&
        s.dragState.draggedTrackIds.length > 0) ??
      false,
  )

  const trackSectionLayout = useMemo(
    () =>
      getTrackSectionLayout({
        viewportHeight: trackRowsViewportHeight,
        tracks: visibleTracks,
        sectionDividerPosition,
        trackTitleBarHeight: editorLayout.timelineClipLabelRowHeight,
      }),
    [
      editorLayout.timelineClipLabelRowHeight,
      sectionDividerPosition,
      trackRowsViewportHeight,
      visibleTracks,
    ],
  )
  const { clampedSectionDividerPosition, videoPaneHeight, audioPaneHeight } = trackSectionLayout

  useLayoutEffect(() => {
    if (setAutoFitPaneHeights(videoPaneHeight, audioPaneHeight)) {
      refreshTrackHeights()
    }
  }, [videoPaneHeight, audioPaneHeight])
  const { handleTrackResizeStart, handleTrackResizeReset } = useTrackHeightResize()
  const videoDisplayHeight = useMemo(
    () => videoTracks.reduce((sum, track) => sum + track.height, 0),
    [videoTracks],
  )
  const audioDisplayHeight = useMemo(
    () => audioTracks.reduce((sum, track) => sum + track.height, 0),
    [audioTracks],
  )
  const videoZoneHeight = useMemo(
    () => Math.max(24, videoPaneHeight - videoDisplayHeight),
    [videoDisplayHeight, videoPaneHeight],
  )
  const audioZoneHeight = useMemo(
    () => Math.max(24, audioPaneHeight - audioDisplayHeight),
    [audioDisplayHeight, audioPaneHeight],
  )
  const getTrackStackOffset = useCallback(
    (sectionTracks: typeof visibleTracks, dropIndex: number, leadingOffset = 0) => {
      return (
        leadingOffset +
        sectionTracks
          .slice(0, Math.max(0, Math.min(dropIndex, sectionTracks.length)))
          .reduce((sum, track) => sum + track.height, 0)
      )
    },
    [],
  )

  useEffect(() => {
    const element = trackHeadersViewportRef.current
    if (!element) return

    const updateHeight = () => {
      setTrackRowsViewportHeight(element.clientHeight)
    }

    updateHeight()
    const observer = new ResizeObserver(updateHeight)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const zoomHandlersRef = useRef(zoomHandlers)
  useEffect(() => {
    zoomHandlersRef.current = zoomHandlers
  }, [zoomHandlers])
  useEffect(() => {
    const el = trackHeadersViewportRef.current
    if (!el) return

    const handler = (event: WheelEvent) => {
      if (event.ctrlKey || event.metaKey) {
        event.preventDefault()
        const z = zoomHandlersRef.current
        if (!z) return
        z.handleZoomChange(computeWheelZoomStep(useZoomStore.getState().level, event.deltaY))
        return
      }

      const sectionEl =
        event.target instanceof Element
          ? (event.target.closest('[data-track-section-scroll]') as HTMLElement | null)
          : null
      const zone = sectionEl?.dataset.trackSectionScroll as 'video' | 'audio' | undefined

      if (event.altKey) {
        event.preventDefault()
        if (!zone) return
        const delta = event.deltaY > 0 ? -4 : 4
        const currentTracks = useItemsStore.getState().tracks
        const nextTracks = resizeTracksOfKindByDelta(currentTracks, zone, delta)
        if (nextTracks !== currentTracks) {
          commitTrackHeights(nextTracks)
        }
        return
      }

      if (event.shiftKey) {
        event.preventDefault()
        const contentScroll = hasTrackSections
          ? zone === 'audio'
            ? audioTrackContentScrollRef.current
            : videoTrackContentScrollRef.current
          : allTrackContentScrollRef.current
        if (!contentScroll) return
        contentScroll.scrollTop += event.deltaY || event.deltaX
      }
    }

    el.addEventListener('wheel', handler, { passive: false })
    return () => el.removeEventListener('wheel', handler)
  }, [hasTrackSections])

  const handleSectionDividerMouseDown = useCallback(
    (event: React.MouseEvent) => {
      if (!hasTrackSections) return

      event.preventDefault()
      event.stopPropagation()
      sectionDividerDragRef.current = {
        startY: event.clientY,
        startDividerPosition: clampedSectionDividerPosition,
      }
      document.body.style.userSelect = 'none'
      document.body.style.cursor = 'row-resize'

      let latestPosition = clampedSectionDividerPosition
      const dividerPreview = createRafCoalescedCallback((position: number) => {
        const previewLayout = getTrackSectionLayout({
          viewportHeight: trackRowsViewportHeight,
          tracks: visibleTracks,
          sectionDividerPosition: position,
          trackTitleBarHeight: editorLayout.timelineClipLabelRowHeight,
        })
        const videoZoneHeight = Math.max(24, previewLayout.videoPaneHeight - videoDisplayHeight)
        const audioZoneHeight = Math.max(24, previewLayout.audioPaneHeight - audioDisplayHeight)
        const roots = [
          trackHeadersRootRef.current,
          timelineContentRef.current?.parentElement ?? null,
        ]
        for (const root of roots) {
          if (!root) continue
          root.style.setProperty(
            '--timeline-video-pane-height',
            `${previewLayout.videoPaneHeight}px`,
          )
          root.style.setProperty(
            '--timeline-audio-pane-height',
            `${previewLayout.audioPaneHeight}px`,
          )
          root.style.setProperty('--timeline-video-zone-height', `${videoZoneHeight}px`)
          root.style.setProperty('--timeline-audio-zone-height', `${audioZoneHeight}px`)
        }

        const videoScrollTop = getBottomAnchoredSectionScrollTop(
          previewLayout.videoPaneHeight,
          videoDisplayHeight,
          videoZoneHeight,
        )
        if (videoTrackContentScrollRef.current) {
          videoTrackContentScrollRef.current.scrollTop = videoScrollTop
        }
        if (videoTrackHeadersScrollRef.current) {
          videoTrackHeadersScrollRef.current.scrollTop = videoScrollTop
        }
      })
      const handleMouseMove = (moveEvent: MouseEvent) => {
        const dragState = sectionDividerDragRef.current
        if (!dragState) return

        const deltaY = moveEvent.clientY - dragState.startY
        latestPosition = clampSectionDividerPosition({
          viewportHeight: trackRowsViewportHeight,
          tracks: visibleTracks,
          requestedDividerPosition: dragState.startDividerPosition + deltaY,
          trackTitleBarHeight: editorLayout.timelineClipLabelRowHeight,
        })
        dividerPreview.queue(latestPosition)
      }

      const handleMouseUp = () => {
        dividerPreview.flush()
        sectionDividerDragRef.current = null
        document.body.style.userSelect = ''
        document.body.style.cursor = ''
        window.removeEventListener('mousemove', handleMouseMove)
        window.removeEventListener('mouseup', handleMouseUp)
        setSectionDividerPosition(latestPosition)
        useSettingsStore.getState().setSetting('timelineSectionDividerPosition', latestPosition)
      }

      window.addEventListener('mousemove', handleMouseMove)
      window.addEventListener('mouseup', handleMouseUp)
    },
    [
      audioDisplayHeight,
      clampedSectionDividerPosition,
      editorLayout.timelineClipLabelRowHeight,
      hasTrackSections,
      trackRowsViewportHeight,
      videoDisplayHeight,
      visibleTracks,
    ],
  )

  const handleTimelineAreaMouseDown = useCallback(
    (event: React.MouseEvent) => {
      if (event.button !== 1) return
      if (!hasTrackSections) return
      handleSectionDividerMouseDown(event)
    },
    [handleSectionDividerMouseDown, hasTrackSections],
  )

  const tracksLength = tracks.length
  const defaultActiveTrackId = useMemo(() => getDefaultActiveTrackId(tracks), [tracks])
  useEffect(() => {
    if (tracksLength > 0 && !activeTrackId && defaultActiveTrackId) {
      setActiveTrack(defaultActiveTrackId)
    }
  }, [tracksLength, activeTrackId, defaultActiveTrackId, setActiveTrack])

  useEffect(() => {
    const syncPairs = [
      {
        source: allTrackContentScrollRef.current,
        target: allTrackHeadersScrollRef.current,
      },
      {
        source: videoTrackContentScrollRef.current,
        target: videoTrackHeadersScrollRef.current,
      },
      {
        source: audioTrackContentScrollRef.current,
        target: audioTrackHeadersScrollRef.current,
      },
    ].filter((pair): pair is { source: HTMLDivElement; target: HTMLDivElement } => {
      return pair.source !== null && pair.target !== null
    })

    const cleanups = syncPairs.map(({ source, target }) => {
      const handleScroll = () => {
        if (target.scrollTop !== source.scrollTop) {
          target.scrollTop = source.scrollTop
        }
      }

      handleScroll()
      source.addEventListener('scroll', handleScroll, { passive: true })
      return () => source.removeEventListener('scroll', handleScroll)
    })

    return () => {
      for (const cleanup of cleanups) {
        cleanup()
      }
    }
  }, [audioTracks.length, hasTrackSections, tracksLength, videoTracks.length])

  useLayoutEffect(() => {
    const content = hasTrackSections
      ? videoTrackContentScrollRef.current
      : videoTracks.length > 0
        ? allTrackContentScrollRef.current
        : null
    const header = hasTrackSections
      ? videoTrackHeadersScrollRef.current
      : videoTracks.length > 0
        ? allTrackHeadersScrollRef.current
        : null

    const anchorToDivider = (element: HTMLDivElement | null) => {
      if (!element) {
        return
      }

      element.scrollTop = Math.max(0, element.scrollHeight - element.clientHeight)
    }

    anchorToDivider(content)
    anchorToDivider(header)
  }, [
    allTrackContentScrollRef,
    allTrackHeadersScrollRef,
    hasTrackSections,
    videoPaneHeight,
    videoDisplayHeight,
    videoTracks.length,
  ])

  const insertedLayer = useInsertedLayer()
  useLayoutEffect(() => {
    if (!activeTrackId) return
    const panes = [
      [videoTrackContentScrollRef.current, videoTrackHeadersScrollRef.current],
      [audioTrackContentScrollRef.current, audioTrackHeadersScrollRef.current],
      [allTrackContentScrollRef.current, allTrackHeadersScrollRef.current],
    ] as const
    for (const [pane, header] of panes) {
      const row = pane?.querySelector<HTMLElement>(`[data-track-id="${CSS.escape(activeTrackId)}"]`)
      if (!pane || !row) continue
      const top = row.getBoundingClientRect().top - pane.getBoundingClientRect().top
      const bottom = top + row.offsetHeight
      if (top < 0 || bottom > pane.clientHeight) {
        pane.scrollTop += top < 0 || row.offsetHeight > pane.clientHeight ? top : bottom - pane.clientHeight
        if (header) header.scrollTop = pane.scrollTop
      }
      break
    }
  }, [activeTrackId, insertedLayer, videoTracks.length, audioTracks.length, tracksLength, videoDisplayHeight, videoPaneHeight])

  useLayoutEffect(() => {
    const timeline = timelineContentRef.current
    const margin = 12
    if (!timeline || !insertedLayer || timeline.clientWidth <= margin * 2) return
    const fitLayer = () => {
      const width = frameToPixelsNow(insertedLayer.durationInFrames)
      if (width > timeline.clientWidth - margin) {
        const zoom = useZoomStore.getState()
        const fit = (timeline.clientWidth - margin * 2) / width
        zoom.setZoomLevelSynchronized(Math.max(ZOOM_MIN, zoom.level * fit))
      }
      const start = frameToPixelsNow(insertedLayer.from)
      const end = frameToPixelsNow(insertedLayer.from + insertedLayer.durationInFrames)
      if (start < timeline.scrollLeft + margin || end > timeline.scrollLeft + timeline.clientWidth - margin) {
        timeline.scrollLeft = Math.max(0, start - margin)
      }
    }
    fitLayer()
    const observer = new ResizeObserver(fitLayer)
    observer.observe(timeline)
    const stop = setTimeout(() => {
      observer.disconnect()
      fitLayer()
    }, INSPECTOR_OPEN_MS)
    return () => {
      clearTimeout(stop)
      observer.disconnect()
    }
  }, [insertedLayer])

  useEffect(() => {
    if (!isTrackDragging) {
      setDropIndicatorIndex(-1)
      return
    }

    let rafId: number
    const updateDropIndicator = () => {
      const newIndex = trackDropIndexRef.current
      setDropIndicatorIndex((prev) => (prev !== newIndex ? newIndex : prev))
      rafId = requestAnimationFrame(updateDropIndicator)
    }

    rafId = requestAnimationFrame(updateDropIndicator)
    return () => {
      if (rafId) cancelAnimationFrame(rafId)
    }
  }, [isTrackDragging])

  useEffect(() => {
    if (!isTrackDragging) return

    const dragState = useSelectionStore.getState().dragState
    if (!dragState?.draggedTrackIds?.length) return

    const draggedIds = new Set(dragState.draggedTrackIds)
    const container = trackHeadersRootRef.current
    if (!container) return

    const headerRows = Array.from(container.querySelectorAll<HTMLElement>('[data-track-id]'))
    const contentRows = Array.from(
      document
        .getElementById('timeline-track-sections')
        ?.querySelectorAll<HTMLElement>('[data-track-id]') ?? [],
    )

    let rafId: number
    const updateDragVisuals = () => {
      const offset = trackDragOffsetRef.current
      for (const el of headerRows) {
        const trackId = el.getAttribute('data-track-id')
        if (trackId && draggedIds.has(trackId)) {
          el.style.transform = `translateY(${offset}px) scale(1.02)`
          el.style.zIndex = '100'
          el.style.opacity = '0.5'
          el.style.transition = 'none'
          el.style.boxShadow = '0 4px 6px -1px rgba(0,0,0,0.1)'
        }
      }
      for (const el of contentRows) {
        const trackId = el.getAttribute('data-track-id')
        if (trackId && draggedIds.has(trackId)) {
          el.style.transform = `translateY(${offset}px)`
          el.style.zIndex = '50'
          el.style.opacity = '0.5'
          el.style.transition = 'none'
        }
      }
      rafId = requestAnimationFrame(updateDragVisuals)
    }

    rafId = requestAnimationFrame(updateDragVisuals)
    return () => {
      cancelAnimationFrame(rafId)
      for (const el of headerRows) {
        el.style.transform = ''
        el.style.zIndex = ''
        el.style.opacity = ''
        el.style.transition = ''
        el.style.boxShadow = ''
      }
      for (const el of contentRows) {
        el.style.transform = ''
        el.style.zIndex = ''
        el.style.opacity = ''
        el.style.transition = ''
      }
    }
  }, [isTrackDragging])

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return

      const target = e.target as HTMLElement
      if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) {
        return
      }

      const key = e.key.toLowerCase()

      if (key === 'escape' && !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) {
        const navStore = useCompositionNavigationStore.getState()
        if (navStore.activeCompositionId !== null) {
          e.preventDefault()
          navStore.exitComposition()
          return
        }
      }
    }

    window.addEventListener('keydown', handleKeyDown)
    return () => {
      window.removeEventListener('keydown', handleKeyDown)
    }
  }, [])

  const addVideoTrackToTop = useCallback(() => {
    const tracks = useItemsStore.getState().tracks
    const newTrack = createClassicTrack({ tracks, kind: 'video', order: 0 })

    addTrack(newTrack)
    setActiveTrack(newTrack.id)
  }, [addTrack, setActiveTrack])

  const appendAudioTrackToSection = useCallback(() => {
    const tracks = useItemsStore.getState().tracks
    const audioAnchorTrack =
      tracks.findLast((track) => getTrackKind(track) === 'audio') ??
      tracks.findLast((track) => getTrackKind(track) === 'video') ??
      tracks.at(-1)

    const newTrack = createClassicTrack({
      tracks,
      kind: 'audio',
      order: audioAnchorTrack ? getAdjacentTrackOrder(tracks, audioAnchorTrack, 'below') : 0,
    })

    setTimelineTracks([...tracks, newTrack])
    setActiveTrack(newTrack.id)
  }, [setActiveTrack, setTimelineTracks])

  const ActiveTrackSizeIcon =
    TRACK_SIZE_OPTIONS.find((option) => option.id === trackSizePreset)?.icon ?? Rows3

  const handleSelectTrackSize = useCallback((preset: (typeof TRACK_SIZE_OPTIONS)[number]) => {
    applyTrackSizePreset(preset.id)
  }, [])

  const handleDeleteEmptyTracks = useCallback(
    (contextTrackId: string) => {
      const { tracks, itemsByTrackId } = useItemsStore.getState()
      removeTracks(getEmptyTrackIdsForRemoval(tracks, itemsByTrackId, contextTrackId))
    },
    [removeTracks],
  )

  const videoDropIndicatorIndex =
    isTrackDragging && dropIndicatorIndex >= 0 && dropIndicatorIndex <= videoTracks.length
      ? dropIndicatorIndex
      : -1
  const audioDropIndicatorIndex =
    isTrackDragging &&
    dropIndicatorIndex >= videoTracks.length &&
    dropIndicatorIndex <= visibleTracks.length
      ? dropIndicatorIndex - videoTracks.length
      : -1
  const singleSectionKind = videoTracks.length > 0 ? 'video' : 'audio'
  const singleSectionTracks = videoTracks.length > 0 ? videoTracks : audioTracks
  const singleSectionHeight = videoTracks.length > 0 ? videoPaneHeight : audioPaneHeight
  const singleSectionZoneHeight = videoTracks.length > 0 ? videoZoneHeight : audioZoneHeight
  const singleDropIndicatorIndex =
    !hasTrackSections &&
    isTrackDragging &&
    dropIndicatorIndex >= 0 &&
    dropIndicatorIndex <= visibleTracks.length
      ? dropIndicatorIndex
      : -1

  const renderTrackHeadersSection = (
    sectionTracks: typeof visibleTracks,
    options: {
      section: 'video' | 'audio'
      height: number
      zoneHeight: number
      scrollRef: React.RefObject<HTMLDivElement | null>
      dropIndicatorLocalIndex: number
      firstTrackFrame: 'with-top-divider' | 'regular'
    },
  ) => (
    <div
      className="relative min-h-0 overflow-hidden"
      style={{
        height: `var(--timeline-${options.section}-pane-height, ${options.height}px)`,
      }}
      data-track-section-scroll={options.section}
    >
      <div ref={options.scrollRef} className="h-full overflow-hidden">
        <div className="relative min-h-full">
          {options.section === 'video' && (
            <div
              aria-hidden="true"
              data-track-header-new-zone="video"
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
              <RowFrame
                key={track.id}
                onResizeMouseDown={(event) => handleTrackResizeStart(event, track.id)}
                onResizeDoubleClick={(event) => handleTrackResizeReset(event, track.id)}
                resizeHandleLabel={`Resize ${track.name} height`}
                resizeHandlePosition={getTrackKind(track) === 'video' ? 'top' : 'bottom'}
              >
                <TrackHeader
                  track={track}
                  isActive={activeTrackId === track.id}
                  isSelected={selectedTrackIdsSet.has(track.id)}
                  canDeleteTrack={deletableTrackIds.has(track.id)}
                  canDeleteEmptyTracks={canDeleteEmptyTracks}
                  onToggleLock={() => toggleTrackLock(track.id)}
                  onToggleSyncLock={() => toggleTrackSyncLock(track.id)}
                  onToggleDisabled={() => toggleTrackDisabled(track.id)}
                  onToggleSolo={() => toggleTrackSolo(track.id)}
                  onCloseGaps={() => closeAllGapsOnTrack(track.id)}
                  onAddVideoTrack={addVideoTrackToTop}
                  onAddAudioTrack={appendAudioTrackToSection}
                  onDeleteTrack={() => removeTracks([track.id])}
                  onDeleteEmptyTracks={() => handleDeleteEmptyTracks(track.id)}
                  onSelect={(e) => {
                    if (trackDragJustDroppedRef.current) return
                    const { activeTrackId } = useSelectionStore.getState()
                    if (e.shiftKey && activeTrackId) {
                      const visibleTracks = useItemsStore.getState().tracks
                      const startIdx = visibleTracks.findIndex((t) => t.id === activeTrackId)
                      const endIdx = visibleTracks.findIndex((t) => t.id === track.id)
                      if (startIdx !== -1 && endIdx !== -1) {
                        const lo = Math.min(startIdx, endIdx)
                        const hi = Math.max(startIdx, endIdx)
                        const rangeIds = visibleTracks.slice(lo, hi + 1).map((t) => t.id)
                        selectTracks(rangeIds)
                      }
                    } else if (e.metaKey || e.ctrlKey) {
                      toggleTrackSelection(track.id)
                    } else {
                      setActiveTrack(track.id)
                    }
                  }}
                />
              </RowFrame>
            )
          })}

          {options.section === 'audio' && (
            <div
              aria-hidden="true"
              data-track-header-new-zone="audio"
              style={{
                height: `var(--timeline-audio-zone-height, ${options.zoneHeight}px)`,
              }}
            />
          )}

          {options.dropIndicatorLocalIndex >= 0 && (
            <div
              className="absolute left-0 right-0 h-0.5 pointer-events-none z-50 shadow-lg bg-primary"
              style={{
                top: getTrackStackOffset(
                  sectionTracks,
                  options.dropIndicatorLocalIndex,
                  options.section === 'video' ? options.zoneHeight : 0,
                ),
              }}
            />
          )}
        </div>
      </div>
    </div>
  )

  return (
    <div
      className="timeline-bg h-full border-t border-border flex flex-col overflow-hidden"
      role="region"
      aria-label={t('timeline.region')}
    >
      {/* Timeline Header */}
      <TimelineHeader
        onZoomChange={zoomHandlers?.handleZoomChange}
        onZoomIn={zoomHandlers?.handleZoomIn}
        onZoomOut={zoomHandlers?.handleZoomOut}
        onZoomToFit={zoomHandlers?.handleZoomToFit}
      />

      {/* Standalone-timeline (sequence) tabs — Main + top-level sequences */}
      <SequenceTabs />

      {/* Composition Breadcrumbs - shown when inside a sub-composition */}
      <CompositionBreadcrumbs />

      {/* Timeline Content */}
      <div
        className="flex-1 flex overflow-hidden min-h-0"
        onMouseDown={handleTimelineAreaMouseDown}
      >
        {/* Track Headers Sidebar */}
        <div
          className="border-r border-border panel-bg flex-shrink-0 flex flex-col overflow-x-hidden"
          style={{ width: EDITOR_LAYOUT_CSS_VALUES.timelineSidebarWidth }}
        >
          {/* Tracks label with controls */}
          <div
            className="flex items-center justify-between px-3 border-b border-border bg-secondary/20 flex-shrink-0"
            style={{ height: EDITOR_LAYOUT_CSS_VALUES.timelineTracksHeaderHeight }}
          >
            {/* Track size flyout */}
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-6 w-6"
                  title={t('timeline.trackSize.label')}
                >
                  <ActiveTrackSizeIcon className="w-3 h-3" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" className="min-w-[10rem]">
                {TRACK_SIZE_OPTIONS.map((option) => {
                  const OptionIcon = option.icon
                  const isActive = trackSizePreset === option.id
                  return (
                    <DropdownMenuItem
                      key={option.id}
                      onSelect={() => handleSelectTrackSize(option)}
                    >
                      <OptionIcon className="w-4 h-4" />
                      <span className="flex-1">{t(option.labelKey)}</span>
                      {isActive ? <Check className="w-4 h-4" /> : null}
                    </DropdownMenuItem>
                  )
                })}
              </DropdownMenuContent>
            </DropdownMenu>
            <div className="flex items-center gap-1">
              {/* Add track flyout */}
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-6 w-6"
                    title={t('timeline.addTrack.label')}
                  >
                    <Plus className="w-3 h-3" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="min-w-[10rem]">
                  <DropdownMenuItem onSelect={() => addVideoTrackToTop()}>
                    <Video className="w-4 h-4" />
                    <span className="flex-1">{t('timeline.addTrack.video')}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => appendAudioTrackToSection()}>
                    <AudioLines className="w-4 h-4" />
                    <span className="flex-1">{t('timeline.addTrack.audio')}</span>
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
              {/* Remove track button */}
              <Button
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => removeTracks(removableTrackIds)}
                disabled={removableTrackIds.length === 0}
                title={
                  tracks.length === 0
                    ? t('timeline.noTracksToRemove')
                    : !activeTrackId && selectedTrackIds.length === 0
                      ? t('timeline.selectTrackToRemove')
                      : selectedTrackIds.length > 0
                        ? t('timeline.removeSelectedTracks', { count: removableTrackIds.length })
                        : t('timeline.removeActiveTrack')
                }
              >
                <Minus className="w-3 h-3" />
              </Button>
            </div>
          </div>

          {/* Track labels - synced scroll (no scrollbar) */}
          <div ref={trackHeadersViewportRef} className="flex-1 overflow-hidden relative">
            <div
              ref={trackHeadersRootRef}
              className="flex h-full min-h-0 flex-col"
              style={
                {
                  '--timeline-video-pane-height': `${videoPaneHeight}px`,
                  '--timeline-audio-pane-height': `${audioPaneHeight}px`,
                  '--timeline-video-zone-height': `${videoZoneHeight}px`,
                  '--timeline-audio-zone-height': `${audioZoneHeight}px`,
                } as React.CSSProperties
              }
            >
              {hasTrackSections ? (
                <>
                  {renderTrackHeadersSection(videoTracks, {
                    section: 'video',
                    height: videoPaneHeight,
                    zoneHeight: videoZoneHeight,
                    scrollRef: videoTrackHeadersScrollRef,
                    dropIndicatorLocalIndex: videoDropIndicatorIndex,
                    firstTrackFrame: 'with-top-divider',
                  })}
                  <TrackSectionDivider onMouseDown={handleSectionDividerMouseDown} />
                  {renderTrackHeadersSection(audioTracks, {
                    section: 'audio',
                    height: audioPaneHeight,
                    zoneHeight: audioZoneHeight,
                    scrollRef: audioTrackHeadersScrollRef,
                    dropIndicatorLocalIndex: audioDropIndicatorIndex,
                    firstTrackFrame: 'regular',
                  })}
                </>
              ) : (
                renderTrackHeadersSection(singleSectionTracks, {
                  section: singleSectionKind,
                  height: singleSectionHeight,
                  zoneHeight: singleSectionZoneHeight,
                  scrollRef: allTrackHeadersScrollRef,
                  dropIndicatorLocalIndex: singleDropIndicatorIndex,
                  firstTrackFrame: 'with-top-divider',
                })
              )}
            </div>
          </div>
        </div>

        {/* Timeline Canvas */}
        <TimelineContent
          duration={duration}
          tracks={visibleTracks}
          scrollRef={timelineContentRef}
          allTracksScrollRef={allTrackContentScrollRef}
          videoTracksScrollRef={videoTrackContentScrollRef}
          audioTracksScrollRef={audioTrackContentScrollRef}
          videoPaneHeight={videoPaneHeight}
          audioPaneHeight={audioPaneHeight}
          onSectionDividerMouseDown={hasTrackSections ? handleSectionDividerMouseDown : undefined}
          onZoomHandlersReady={setZoomHandlers}
        />
      </div>

      <div className="flex flex-shrink-0 overflow-hidden">
        <div
          className="border-r border-border panel-bg flex-shrink-0"
          style={{ width: EDITOR_LAYOUT_CSS_VALUES.timelineSidebarWidth }}
        />
        <div className="flex-1 min-w-0">
          <TimelineNavigator actualDuration={duration} scrollContainerRef={timelineContentRef} />
        </div>
      </div>
      <KeyframeGraphPanel
        isOpen={keyframePanelOpen}
        placement="bottom"
        surface="edit"
        propertyColumnWidth={editorLayout.timelineSidebarWidth - 1}
        timelineScrollContainerRef={timelineContentRef}
        onClose={() => setKeyframePanelOpen(false)}
      />
      <SpeedCurvePanel
        itemId={speedCurveItemId}
        propertyColumnWidth={editorLayout.timelineSidebarWidth - 1}
        timelineScrollContainerRef={timelineContentRef}
        onClose={closeSpeedCurvePanel}
      />
      <ReplaceMediaDialog />
      <TransitionDragTooltip />
    </div>
  )
})
