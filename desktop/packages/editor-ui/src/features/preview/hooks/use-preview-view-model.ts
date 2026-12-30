import { useCallback, useLayoutEffect, useMemo, useRef, useState } from 'react'
import {
  useItemsStore,
  useKeyframesStore,
  useMediaDependencyStore,
  useTimelineSettingsStore,
  useTransitionsStore,
} from '@/features/preview/deps/timeline-store'
import type { TimelineItem } from '@/types/timeline'
import { useSelectionStore } from '@/shared/state/selection'
import {
  getProjectBrokenMediaIds,
  useMediaLibraryStore,
} from '@/features/preview/deps/media-library'
import { useBlobUrlVersion } from '@/infrastructure/browser/blob-url-manager'
import { usePlaybackStore } from '@/shared/state/playback'
import { useMaskEditorStore } from '../stores/mask-editor-store'
import { isMarqueeJustFinished } from '@/shared/marquee/use-marquee-selection'
import { getPreviewNeedsOverflow, getPreviewPlayerSize } from '../utils/preview-pixel-snap'

interface PreviewProjectDimensions {
  width: number
  height: number
}

interface PreviewContainerDimensions {
  width: number
  height: number
}

interface UsePreviewViewModelParams {
  project: PreviewProjectDimensions
  containerSize: PreviewContainerDimensions
  suspendOverlay: boolean
  itemsSnapshot: {
    items: TimelineItem[]
    itemsByTrackId: Record<string, TimelineItem[]>
  }
}

export function usePreviewViewModel({
  project,
  containerSize,
  suspendOverlay,
  itemsSnapshot,
}: UsePreviewViewModelParams) {
  const playerContainerRef = useRef<HTMLDivElement>(null)
  const backgroundRef = useRef<HTMLDivElement>(null)
  const [playerContainerRect, setPlayerContainerRect] = useState<DOMRect | null>(null)

  const fps = useTimelineSettingsStore((s) => s.fps)
  const tracks = useItemsStore((s) => s.tracks)
  const keyframes = useKeyframesStore((s) => s.keyframes)
  const { items, itemsByTrackId } = itemsSnapshot
  const mediaDependencyVersion = useMediaDependencyStore((s) => s.mediaDependencyVersion)
  const transitions = useTransitionsStore((s) => s.transitions)
  const mediaById = useMediaLibraryStore((s) => s.mediaById)
  const brokenMediaCount = useMediaLibraryStore(
    (s) => getProjectBrokenMediaIds(s.brokenMediaIds, s.mediaById).length,
  )
  const isMaskEditingActive = useMaskEditorStore((s) => s.isEditing)
  const zoom = usePlaybackStore((s) => s.zoom)
  const useProxy = usePlaybackStore((s) => s.useProxy)
  const busAudioEq = usePlaybackStore((s) => s.busAudioEq)
  const blobUrlVersion = useBlobUrlVersion()
  const proxyStatus = useMediaLibraryStore((s) => s.proxyStatus)
  const proxyReadyCount = useMemo(() => {
    let count = 0
    for (const status of proxyStatus.values()) {
      if (status === 'ready') count++
    }
    return count
  }, [proxyStatus])

  const containerWidth = containerSize.width
  const containerHeight = containerSize.height
  const projectWidth = project.width
  const projectHeight = project.height
  const playerSize = useMemo(
    () =>
      getPreviewPlayerSize({
        sourceSize: { width: projectWidth, height: projectHeight },
        containerSize: { width: containerWidth, height: containerHeight },
        zoom,
      }),
    [containerHeight, containerWidth, projectHeight, projectWidth, zoom],
  )

  const needsOverflow = useMemo(
    () => getPreviewNeedsOverflow({ playerSize, containerSize, zoom }),
    [containerSize, playerSize, zoom],
  )

  const setPlayerContainerRefCallback = useCallback((el: HTMLDivElement | null) => {
    playerContainerRef.current = el
    if (el) {
      setPlayerContainerRect(el.getBoundingClientRect())
    }
  }, [])

  useLayoutEffect(() => {
    if (suspendOverlay) return
    const container = playerContainerRef.current
    if (!container) return

    const updateRect = () => {
      const nextRect = container.getBoundingClientRect()
      setPlayerContainerRect((prev) => {
        if (
          prev &&
          prev.left === nextRect.left &&
          prev.top === nextRect.top &&
          prev.width === nextRect.width &&
          prev.height === nextRect.height
        ) {
          return prev
        }
        return nextRect
      })
    }

    updateRect()

    let frame = 0
    const scheduleUpdateRect = () => {
      if (frame) return
      frame = window.requestAnimationFrame(() => {
        frame = 0
        updateRect()
      })
    }

    const resizeObserver = new ResizeObserver(scheduleUpdateRect)
    resizeObserver.observe(container)

    window.addEventListener('scroll', scheduleUpdateRect, true)
    window.addEventListener('resize', scheduleUpdateRect)

    return () => {
      if (frame) window.cancelAnimationFrame(frame)
      resizeObserver.disconnect()
      window.removeEventListener('scroll', scheduleUpdateRect, true)
      window.removeEventListener('resize', scheduleUpdateRect)
    }
  }, [suspendOverlay, isMaskEditingActive])

  const handleBackgroundClick = useCallback(
    (event: React.MouseEvent) => {
      if (isMaskEditingActive) {
        event.stopPropagation()
        return
      }
      if (isMarqueeJustFinished()) return

      const target = event.target as HTMLElement
      if (target.closest('[data-gizmo]')) return

      useSelectionStore.getState().clearItemSelection()
    },
    [isMaskEditingActive],
  )

  return {
    fps,
    tracks,
    keyframes,
    items,
    itemsByTrackId,
    mediaDependencyVersion,
    transitions,
    mediaById,
    brokenMediaCount,
    isMaskEditingActive,
    zoom,
    useProxy,
    busAudioEq,
    blobUrlVersion,
    proxyReadyCount,
    playerSize,
    needsOverflow,
    playerContainerRef,
    playerContainerRect,
    backgroundRef,
    setPlayerContainerRefCallback,
    handleBackgroundClick,
  }
}
