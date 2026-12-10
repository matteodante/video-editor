import type { ItemKeyframes } from '@/types/keyframe'
import type { CompositionItem } from '@/types/timeline'
import { timelineToSourceFrames } from '@/features/editor/deps/timeline-utils'
import { applyAutoKeyframeOperations, setTimeRemap } from '@/features/editor/deps/timeline-store'
import { getAutoKeyframeOperation } from '@/features/editor/deps/keyframes'

interface NestedTimeline {
  fps: number
  durationInFrames: number
}

/** The last nested time a composition can show: its final frame, in seconds. */
export function getNestedDurationSeconds(composition: NestedTimeline): number {
  return Math.max(0, (composition.durationInFrames - 1) / composition.fps)
}

export function clampNestedTime(seconds: number, composition: NestedTimeline): number {
  return Math.min(getNestedDurationSeconds(composition), Math.max(0, seconds))
}

/**
 * The nested time a composition item shows at timeline `frame` without remapping:
 * `sourceStart` plus the elapsed clip time scaled by `speed`, in seconds. A playhead outside
 * the clip reads its first or last frame.
 */
export function getNestedTimeAtFrame(
  item: CompositionItem,
  composition: NestedTimeline,
  timelineFps: number,
  frame: number,
): number {
  const sourceFps = item.sourceFps ?? composition.fps
  const lastFrame = item.from + Math.max(0, item.durationInFrames - 1)
  const elapsed = Math.min(lastFrame, Math.max(item.from, frame)) - item.from
  const sourceFrames =
    (item.sourceStart ?? 0) +
    timelineToSourceFrames(elapsed, item.speed ?? 1, timelineFps, sourceFps)
  return clampNestedTime(sourceFrames / sourceFps, composition)
}

/**
 * Commit a nested time, clamped to the composition. With keys on the `timeRemap` lane (or
 * auto-key on) it takes a keyframe at the playhead; otherwise the stored value changes.
 */
export function commitTimeRemapSeconds(
  item: CompositionItem,
  composition: NestedTimeline,
  seconds: number,
  itemKeyframes: ItemKeyframes | undefined,
  currentFrame: number,
): void {
  const clamped = clampNestedTime(seconds, composition)
  const operation = getAutoKeyframeOperation(item, itemKeyframes, 'timeRemap', clamped, currentFrame)
  if (operation) applyAutoKeyframeOperations([operation])
  else setTimeRemap(item.id, clamped)
}
