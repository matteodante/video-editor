import type { TimelineItem } from '@/types/timeline'
import { floorFraction, multiplyFractions, rateRatio, toRate, type Rate } from '@/studio/time'
import {
  clipSourcePosition,
  MAX_CURVE_SPEED,
  MIN_CURVE_SPEED,
  speedAt,
  type SpeedCurve,
  type SpeedEase,
  type SpeedKey,
} from '@/studio/speed'
import { exactAreaAt } from '../exact-curve'

export function curveOnItem(item: TimelineItem): SpeedCurve {
  if (item.speedCurve !== undefined) return item.speedCurve
  const duration = Math.max(1, Math.round(item.durationInFrames))
  const speed = clampCurveSpeed(item.speed ?? 1)
  return {
    keys: [
      { frame: 0, speed },
      { frame: duration, speed },
    ],
  }
}

export function clampCurveSpeed(speed: number): number {
  if (!Number.isFinite(speed)) return 1
  return Math.min(MAX_CURVE_SPEED, Math.max(MIN_CURVE_SPEED, speed))
}

export function roundCurveSpeed(speed: number): number {
  return Math.round(speed * 100) / 100
}

function authoredKey(key: SpeedKey, change: { frame?: number; speed?: number } = {}): SpeedKey {
  return {
    frame: change.frame ?? key.frame,
    speed: change.speed ?? key.speed,
    ...(key.ease !== undefined ? { ease: key.ease } : {}),
  }
}

function withKeyChanged(
  keys: readonly SpeedKey[],
  index: number,
  change: { frame?: number; speed?: number },
): SpeedKey[] {
  return keys.map((key, keyIndex) => {
    if (keyIndex === index) return authoredKey(key, change)
    if (keyIndex === index - 1 && key.easeSlice !== undefined) return authoredKey(key)
    return key
  })
}

export function withKeySpeed(curve: SpeedCurve, index: number, speed: number): SpeedCurve {
  return { keys: withKeyChanged(curve.keys, index, { speed: clampCurveSpeed(speed) }) }
}

export function withKeyEase(curve: SpeedCurve, index: number, ease: SpeedEase): SpeedCurve {
  if (index < 0 || index >= curve.keys.length - 1) return curve
  return {
    keys: curve.keys.map((key, keyIndex) => {
      if (keyIndex !== index) return key
      const plain = { frame: key.frame, speed: key.speed }
      return ease === 'linear' ? plain : { ...plain, ease }
    }),
  }
}

export function withKeyFrame(curve: SpeedCurve, index: number, frame: number): SpeedCurve {
  const keys = curve.keys
  if (index <= 0 || index >= keys.length - 1) return curve
  const previous = keys[index - 1]!
  const next = keys[index + 1]!
  const target = Math.round(frame)
  const clamped = Math.min(next.frame - 1, Math.max(previous.frame + 1, target))
  return { keys: withKeyChanged(keys, index, { frame: clamped }) }
}

const EASED_SEGMENT_SAMPLES = 24

export function plottedCurvePoints(curve: SpeedCurve): Array<{ frame: number; speed: number }> {
  const points: Array<{ frame: number; speed: number }> = []
  for (const [index, key] of curve.keys.entries()) {
    points.push({ frame: key.frame, speed: key.speed })
    const next = curve.keys[index + 1]
    if (next === undefined || key.ease === undefined || key.ease === 'linear') continue
    for (let step = 1; step < EASED_SEGMENT_SAMPLES; step++) {
      const frame = key.frame + ((next.frame - key.frame) * step) / EASED_SEGMENT_SAMPLES
      points.push({ frame, speed: speedAt(curve, frame) })
    }
  }
  return points
}

export function slowestFrameRate(
  curve: SpeedCurve,
  item: TimelineItem,
  projectFps: number,
): number {
  const slowest = Math.min(...curve.keys.map((key) => key.speed))
  return (item.sourceFps ?? projectFps) * slowest
}

export function isBelowProjectRate(fps: number, projectFps: number): boolean {
  return fps < projectFps - 0.01
}

function itemRates(
  item: TimelineItem,
  projectFps: number,
): {
  sourceRate: Rate
  projectRate: Rate
} {
  return {
    sourceRate: toRate(item.sourceFps ?? projectFps),
    projectRate: toRate(projectFps),
  }
}

export function keySourceFrame(
  curve: SpeedCurve,
  frame: number,
  item: TimelineItem,
  projectFps: number,
): number {
  return clipSourcePosition({ ...item, speedCurve: curve }, frame, projectFps).frame
}

export function sourceFramesUsed(
  curve: SpeedCurve,
  item: TimelineItem,
  projectFps: number,
): number {
  const { sourceRate, projectRate } = itemRates(item, projectFps)
  const duration = Math.max(1, Math.round(item.durationInFrames))
  return Number(
    floorFraction(
      multiplyFractions(exactAreaAt(curve, duration), rateRatio(sourceRate, projectRate)),
    ),
  )
}

export function speedAtPlayhead(
  curve: SpeedCurve,
  playhead: number,
  item: TimelineItem,
): { frame: number; speed: number } {
  const duration = Math.max(1, Math.round(item.durationInFrames))
  const relative = Math.min(duration, Math.max(0, Math.round(playhead - item.from)))
  return { frame: relative, speed: speedAt(curve, relative) }
}

function pinnedKeyIndexes(curve: SpeedCurve): { first: number; last: number } {
  return { first: 0, last: Math.max(0, curve.keys.length - 1) }
}

export interface CurveKeyRow {
  frame: number
  speed: number
  sourceFrame: number
  pinned: boolean
  ease: SpeedEase
}

export function curveKeyRows(
  curve: SpeedCurve,
  item: TimelineItem,
  projectFps: number,
): CurveKeyRow[] {
  const { last } = pinnedKeyIndexes(curve)
  return curve.keys.map((key: SpeedKey, index: number) => ({
    frame: key.frame,
    speed: key.speed,
    sourceFrame: keySourceFrame(curve, key.frame, item, projectFps),
    pinned: index === 0 || index === last,
    ease: index === last ? 'linear' : (key.ease ?? 'linear'),
  }))
}
