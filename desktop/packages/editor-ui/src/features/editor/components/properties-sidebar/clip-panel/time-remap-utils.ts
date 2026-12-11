import type { ItemKeyframes } from '@/types/keyframe'
import type { CompositionItem } from '@/types/timeline'
import { applyAutoKeyframeOperations, setTimeRemap } from '@/features/editor/deps/timeline-store'
import { getAutoKeyframeOperation, getPropertyKeyframes } from '@/features/editor/deps/keyframes'

interface NestedTimeline {
  fps: number
  durationInFrames: number
}

/** The last nested time a composition can show: its final frame, in seconds. */
export function getNestedDurationSeconds(composition: NestedTimeline): number {
  if (composition.durationInFrames <= 1 || !Number.isFinite(composition.fps) || composition.fps <= 0) {
    return 0
  }
  return Math.max(0, (composition.durationInFrames - 1) / composition.fps)
}

export function clampNestedTime(seconds: number, composition: NestedTimeline): number {
  return Math.min(getNestedDurationSeconds(composition), Math.max(0, seconds))
}

/**
 * Whether Time Remapping is active on `item`: either `timeRemap` is set or the `timeRemap`
 * keyframe lane holds keys (matching Rust `timeline/precomp.rs`).
 */
export function isTimeRemapEnabled(
  item: CompositionItem,
  itemKeyframes: ItemKeyframes | undefined,
): boolean {
  return item.timeRemap !== undefined || getPropertyKeyframes(itemKeyframes, 'timeRemap').length > 0
}

/**
 * Toggle Time Remapping through the Rust session command: enabling passes the playhead `frame`
 * so Rust computes the natural nested time using the composition's authoritative `fps`, and
 * disabling clears both `timeRemap` and its keyframe lane in one undo step.
 */
export function toggleTimeRemap(itemId: string, enabled: boolean, frame: number): void {
  setTimeRemap(itemId, enabled ? { enabled: true, frame } : null)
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
