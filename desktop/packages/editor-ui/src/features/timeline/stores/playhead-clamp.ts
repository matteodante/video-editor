import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore } from './items-store'
import { useCompositionsStore } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'

export interface PlayheadShorteningBaseline {
  readonly timelineEnd: number
  readonly playheadFrame: number
}

/**
 * Returns the end frame (exclusive, i.e. total frames) of the active timeline, or 0 when empty.
 */
export function readActiveTimelineEndFrame(): number {
  const activeId = useCompositionNavigationStore.getState().activeCompositionId
  const activeComp = activeId
    ? useCompositionsStore.getState().compositionById[activeId]
    : undefined
  if (activeComp?.editorKind === 'composite-2d') {
    return Math.max(0, Math.round(activeComp.durationInFrames))
  }
  return Math.max(0, Math.round(useItemsStore.getState().maxItemEndFrame))
}

export function capturePlayheadShorteningBaseline(): PlayheadShorteningBaseline {
  return {
    timelineEnd: readActiveTimelineEndFrame(),
    playheadFrame: usePlaybackStore.getState().currentFrame,
  }
}

/**
 * After a committed edit shortens the active timeline, clamps the playhead to the last frame
 * (`newEnd - 1`) ONLY if:
 * - the timeline was non-empty before and is still non-empty after (`newEnd > 0`)
 * - the edit actually shortened the timeline (`newEnd < baseline.timelineEnd`)
 * - the playhead was inside the timeline before (`baseline.playheadFrame < baseline.timelineEnd`)
 * - the current playhead is now past the new last frame (`currentFrame >= newEnd`).
 */
export function clampPlayheadAfterShortening(
  baseline: PlayheadShorteningBaseline | null | undefined,
): void {
  if (!baseline || baseline.timelineEnd <= 0) return
  if (baseline.playheadFrame >= baseline.timelineEnd) return

  const newEnd = readActiveTimelineEndFrame()
  if (newEnd <= 0 || newEnd >= baseline.timelineEnd) return

  const playback = usePlaybackStore.getState()
  if (playback.isPlaying) return
  if (playback.currentFrame >= newEnd) {
    playback.setCurrentFrame(Math.max(0, newEnd - 1))
  }
}
