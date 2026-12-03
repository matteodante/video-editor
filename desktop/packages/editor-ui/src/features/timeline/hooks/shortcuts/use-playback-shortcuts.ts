import { useCallback } from 'react'
import { useHotkeys } from 'react-hotkeys-hook'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  cancelRamPreviewSession,
  startRamPreviewSession,
  usePreviewCacheStore,
} from '@/shared/state/preview-cache'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useItemsStore } from '../../stores/items-store'
import { useMarkersStore } from '../../stores/markers-store'
import { useTransitionsStore } from '../../stores/transitions-store'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import type { TimelineShortcutCallbacks } from '../use-timeline-shortcuts'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import { getFilteredItemSnapEdges } from '../../utils/timeline-snap-utils'
import { getVisibleTrackIds } from '../../utils/group-utils'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'

function getSnapPoints(): number[] {
  const items = useItemsStore.getState().items
  const markers = useMarkersStore.getState().markers
  const transitions = useTransitionsStore.getState().transitions
  const tracks = useItemsStore.getState().tracks
  const visibleTrackIds = getVisibleTrackIds(tracks)
  const points = new Set<number>()

  for (const edge of getFilteredItemSnapEdges(items, transitions, visibleTrackIds)) {
    points.add(edge.frame)
  }
  for (const marker of markers) {
    points.add(marker.frame)
  }
  return Array.from(points).sort((a, b) => a - b)
}

export function usePlaybackShortcuts(callbacks: TimelineShortcutCallbacks) {
  const hotkeys = useResolvedHotkeys()
  const togglePlayPause = usePlaybackStore((s) => s.togglePlayPause)
  const shuttleForward = usePlaybackStore((s) => s.shuttleForward)
  const shuttleReverse = usePlaybackStore((s) => s.shuttleReverse)
  const pause = usePlaybackStore((s) => s.pause)
  const setCurrentFrame = usePlaybackStore((s) => s.setCurrentFrame)
  const setPreviewFrame = usePlaybackStore((s) => s.setPreviewFrame)
  const setDisplayedFrame = usePreviewBridgeStore((s) => s.setDisplayedFrame)
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const commitTimelineSeek = useCallback(
    (frame: number) => {
      setPreviewFrame(null)
      setDisplayedFrame(null)
      setCurrentFrame(frame)
    },
    [setPreviewFrame, setDisplayedFrame, setCurrentFrame],
  )

  useHotkeys(
    hotkeys.PLAY_PAUSE,
    (event) => {
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.toggle()
        return
      }
      const cache = usePreviewCacheStore.getState()
      if (cache.active) {
        const replayFrom = Math.max(0, cache.lastOriginFrame ?? cache.rangeStart)
        commitTimelineSeek(replayFrom)
        usePlaybackStore.getState().play()
        callbacks.onPlay?.()
        return
      }
      togglePlayPause()
      if (isPlaying && callbacks.onPause) {
        callbacks.onPause()
      } else if (!isPlaying && callbacks.onPlay) {
        callbacks.onPlay()
      }
    },
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [togglePlayPause, isPlaying, callbacks, commitTimelineSeek],
  )

  useHotkeys(
    hotkeys.RENDER_PREVIEW,
    (event) => {
      event.preventDefault()
      const cache = usePreviewCacheStore.getState()
      if (cache.active) {
        cancelRamPreviewSession()
        return
      }
      const { inPoint, outPoint } = useMarkersStore.getState()
      const items = useItemsStore.getState().items
      const totalFrames = items.reduce((max, item) => Math.max(max, item.from + item.durationInFrames), 0)
      if (totalFrames <= 0) return
      const currentFrame = usePlaybackStore.getState().currentFrame
      const hasInOut = inPoint !== null && outPoint !== null && outPoint > inPoint
      const start = hasInOut
        ? inPoint
        : currentFrame >= totalFrames - 1
          ? 0
          : Math.max(0, currentFrame)
      const end = hasInOut ? outPoint : Math.max(start + 1, totalFrames)
      void startRamPreviewSession(start, end, { wrapBeforeOrigin: !hasInOut }).catch(() => {})
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    'escape',
    () => {
      if (usePreviewCacheStore.getState().active) {
        cancelRamPreviewSession()
      }
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    'l',
    (event) => {
      if (event.repeat) return
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.shuttleForward()
        return
      }
      const wasPlaying = usePlaybackStore.getState().isPlaying
      shuttleForward()
      if (!wasPlaying) {
        callbacks.onPlay?.()
      }
    },
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [callbacks, shuttleForward],
  )

  useHotkeys(
    'j',
    (event) => {
      if (event.repeat) return
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.shuttleReverse()
        return
      }
      const wasPlaying = usePlaybackStore.getState().isPlaying
      shuttleReverse()
      if (!wasPlaying) {
        callbacks.onPlay?.()
      }
    },
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [callbacks, shuttleReverse],
  )

  useHotkeys(
    'k',
    (event) => {
      if (event.repeat) return
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        if (!playerMethods.isPlaying()) return
        event.preventDefault()
        event.stopPropagation()
        playerMethods.pause()
        return
      }
      if (!usePlaybackStore.getState().isPlaying) return
      event.preventDefault()
      event.stopPropagation()
      pause()
      callbacks.onPause?.()
    },
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [callbacks, pause],
  )

  useHotkeys(
    hotkeys.PREVIOUS_FRAME,
    (event) => {
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.frameBack(1)
        return
      }
      const currentFrame = usePlaybackStore.getState().currentFrame
      commitTimelineSeek(Math.max(0, currentFrame - 1))
    },
    HOTKEY_OPTIONS,
    [commitTimelineSeek],
  )

  useHotkeys(
    hotkeys.NEXT_FRAME,
    (event) => {
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.frameForward(1)
        return
      }
      const currentFrame = usePlaybackStore.getState().currentFrame
      commitTimelineSeek(currentFrame + 1)
    },
    HOTKEY_OPTIONS,
    [commitTimelineSeek],
  )

  useHotkeys(
    hotkeys.GO_TO_START,
    (event) => {
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.seek(0)
        return
      }
      commitTimelineSeek(0)
    },
    HOTKEY_OPTIONS,
    [commitTimelineSeek],
  )

  useHotkeys(
    hotkeys.GO_TO_END,
    (event) => {
      event.preventDefault()
      const { hoveredPanel, playerMethods } = useSourcePlayerStore.getState()
      if (hoveredPanel === 'source' && playerMethods) {
        playerMethods.seek(playerMethods.getDurationInFrames() - 1)
        return
      }
      const currentItems = useItemsStore.getState().items
      const lastFrame = currentItems.reduce((max, item) => {
        const itemEnd = item.from + item.durationInFrames
        return Math.max(max, itemEnd)
      }, 0)
      commitTimelineSeek(lastFrame)
    },
    HOTKEY_OPTIONS,
    [commitTimelineSeek],
  )

  useHotkeys(
    hotkeys.NEXT_SNAP_POINT,
    (event) => {
      event.preventDefault()
      const currentFrame = usePlaybackStore.getState().currentFrame
      const nextEdge = getSnapPoints().find((edge) => edge > currentFrame)
      if (nextEdge !== undefined) {
        commitTimelineSeek(nextEdge)
      }
    },
    HOTKEY_OPTIONS,
    [commitTimelineSeek],
  )

  useHotkeys(
    hotkeys.PREVIOUS_SNAP_POINT,
    (event) => {
      event.preventDefault()
      const currentFrame = usePlaybackStore.getState().currentFrame
      const snapPoints = getSnapPoints()
      let previousEdge: number | undefined
      for (let i = snapPoints.length - 1; i >= 0; i--) {
        if (snapPoints[i]! < currentFrame) {
          previousEdge = snapPoints[i]!
          break
        }
      }
      if (previousEdge !== undefined) {
        commitTimelineSeek(previousEdge)
      }
    },
    HOTKEY_OPTIONS,
    [commitTimelineSeek],
  )
}
