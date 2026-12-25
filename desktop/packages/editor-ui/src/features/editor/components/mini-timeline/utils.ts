import { usePlaybackStore } from '@/shared/state/playback'
import { MINI_TIMELINE_MIN_FRAMES } from './constants'

export function resolveMiniTimelineMaxFrame(params: {
  items: readonly { from: number; durationInFrames: number }[]
  markers?: readonly { frame: number }[]
  inPoint?: number | null
  outPoint?: number | null
}): number {
  const { items, markers = [], inPoint = null, outPoint = null } = params
  const itemMax = items.reduce((max, item) => Math.max(max, item.from + item.durationInFrames), 0)
  const markerMax = markers.reduce((max, marker) => Math.max(max, marker.frame), 0)
  return Math.max(MINI_TIMELINE_MIN_FRAMES, itemMax, markerMax, inPoint ?? 0, outPoint ?? 0)
}

export function getMiniTimelineDisplayFrame(suppressPreview = false): number {
  const playbackState = usePlaybackStore.getState()
  if (suppressPreview) return playbackState.currentFrame
  return playbackState.previewFrame ?? playbackState.currentFrame
}
