import { useEffect } from 'react'
import { usePlaybackStore } from '@/shared/state/playback'
import { mainTimelineScrubActiveRef } from '@/shared/timeline/main-timeline-scrub'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { frameToPixelsNow } from '../utils/zoom-conversions'

function isInView(frame: number): boolean {
  const { scrollLeft, viewportWidth } = useTimelineViewportStore.getState()
  const x = frameToPixelsNow(frame)
  return x >= scrollLeft && x <= scrollLeft + viewportWidth
}

/**
 * Scrolls the timeline to the playhead when it leaves the view. Playback does not pull back a person
 * who scrolled away to look at something else, and a drag of the playhead scrolls by itself.
 */
export function followPlayhead(frame: number, previousFrame: number, isPlaying: boolean): void {
  const { viewportWidth, requestScrollToFrame } = useTimelineViewportStore.getState()
  if (viewportWidth === 0 || frame === previousFrame || isInView(frame)) return
  if (mainTimelineScrubActiveRef.current || useTimelineSettingsStore.getState().isTimelineLoading) return
  if (isPlaying && !isInView(previousFrame)) return
  requestScrollToFrame(frame)
}

export function useFollowPlayhead(): void {
  useEffect(
    () =>
      usePlaybackStore.subscribe((state, previous) =>
        followPlayhead(state.currentFrame, previous.currentFrame, state.isPlaying),
      ),
    [],
  )
}
