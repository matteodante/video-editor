import type { AudioAutomationPoint } from '@/types/audio'
import { clamp, dbToFaderFraction, type AutomationLane } from './mixer-model'

/** Vertical inset (px) of a lane drawn over a track row, so its extremes stay visible. */
export const LANE_INSET_PX = 3

export interface LanePath {
  /** Polyline points `x,y` from the first keyframe to the last. */
  points: string
  firstX: number
  firstY: number
  lastX: number
  lastY: number
}

/** Where a lane value sits on the row's height: volume on the fader taper, pan with centre in the middle. */
export function laneFraction(lane: AutomationLane, value: number): number {
  return lane === 'volume' ? dbToFaderFraction(value) : (clamp(value, -1, 1) + 1) / 2
}

/**
 * The lane as drawn over a track row: straight segments between keyframes (a `hold` keyframe steps at
 * the next one), flat before the first and after the last. `null` for an empty lane.
 */
export function buildLanePath(
  lane: AutomationLane,
  keyframes: readonly AudioAutomationPoint[],
  frameToPixels: (frame: number) => number,
  height: number,
): LanePath | null {
  if (keyframes.length === 0) return null
  const span = Math.max(0, height - LANE_INSET_PX * 2)
  const y = (value: number) => LANE_INSET_PX + (1 - laneFraction(lane, value)) * span
  const sorted = [...keyframes].sort((a, b) => a.frame - b.frame)
  const coords: string[] = []
  sorted.forEach((point, i) => {
    const x = frameToPixels(point.frame)
    const previous = sorted[i - 1]
    if (previous?.easing === 'hold') coords.push(`${x.toFixed(1)},${y(previous.value).toFixed(1)}`)
    coords.push(`${x.toFixed(1)},${y(point.value).toFixed(1)}`)
  })
  const first = sorted[0]
  const last = sorted[sorted.length - 1]
  if (!first || !last) return null
  return {
    points: coords.join(' '),
    firstX: frameToPixels(first.frame),
    firstY: y(first.value),
    lastX: frameToPixels(last.frame),
    lastY: y(last.value),
  }
}
