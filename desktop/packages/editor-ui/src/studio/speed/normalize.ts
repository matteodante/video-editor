import { MAX_SPEED_DENOMINATOR } from '@/studio/time'
import { MAX_CURVE_SPEED, MIN_CURVE_SPEED, type SpeedCurve, type SpeedKey } from './curve'
import { isSpeedEase, type SpeedEase, type SpeedEaseSlice } from './ease'

export const MAX_RAMP_SEGMENT_FRAMES = Math.floor(MAX_SPEED_DENOMINATOR / 100)

function hasOverlongRamp(keys: readonly SpeedKey[]): boolean {
  for (let index = 1; index < keys.length; index++) {
    const start = keys[index - 1]!
    const end = keys[index]!
    if (start.speed !== end.speed && end.frame - start.frame > MAX_RAMP_SEGMENT_FRAMES) {
      return true
    }
  }
  return false
}

interface ReadKey {
  readonly frame: number
  readonly speed: number
  readonly ease: SpeedEase | undefined
  readonly easeSlice: unknown
}

function readKey(value: unknown): ReadKey | undefined {
  if (typeof value !== 'object' || value === null) return undefined
  const candidate = value as { frame?: unknown; speed?: unknown; ease?: unknown; easeSlice?: unknown }
  const { frame, speed, ease } = candidate
  if (typeof frame !== 'number' || !Number.isFinite(frame)) return undefined
  if (typeof speed !== 'number' || !Number.isFinite(speed)) return undefined
  return {
    frame,
    speed,
    ease: isSpeedEase(ease) && ease !== 'linear' ? ease : undefined,
    easeSlice: candidate.easeSlice,
  }
}

function clampSpeed(speed: number): number {
  return Math.min(MAX_CURVE_SPEED, Math.max(MIN_CURVE_SPEED, speed))
}

function readSlice(value: unknown, segmentLength: number): SpeedEaseSlice | undefined {
  if (typeof value !== 'object' || value === null) return undefined
  const { offset, length, from, to } = value as Record<string, unknown>
  if (!isWhole(offset, 0) || !isWhole(length, 1)) return undefined
  if (offset + segmentLength > length) return undefined
  if (!isFiniteNumber(from) || !isFiniteNumber(to)) return undefined
  return { offset, length, from: clampSpeed(from), to: clampSpeed(to) }
}

function isWhole(value: unknown, minimum: number): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= minimum
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value)
}

export function normalizeSpeedCurve(
  curve: SpeedCurve | undefined,
  durationInFrames: number,
): SpeedCurve | undefined {
  if (curve === undefined) return undefined
  if (!Array.isArray(curve.keys)) return undefined
  const keys: readonly unknown[] = curve.keys
  if (keys.length === 0) return undefined
  if (!Number.isFinite(durationInFrames) || durationInFrames < 1) return undefined
  const duration = Math.round(durationInFrames)

  const keyAtFrame = new Map<number, ReadKey & { frame: number }>()
  for (const value of keys) {
    const key = readKey(value)
    if (key === undefined) return undefined
    const frame = Math.min(duration, Math.max(0, Math.round(key.frame)))
    keyAtFrame.set(frame, { ...key, frame, speed: clampSpeed(key.speed) })
  }

  const frames = [...keyAtFrame.keys()].sort((left, right) => left - right)
  const normalized: SpeedKey[] = frames.map((frame, index) => {
    const key = keyAtFrame.get(frame)!
    const next = frames[index + 1]
    if (key.ease === undefined || next === undefined) return { frame, speed: key.speed }
    const easeSlice = readSlice(key.easeSlice, next - frame)
    return {
      frame,
      speed: key.speed,
      ease: key.ease,
      ...(easeSlice !== undefined ? { easeSlice } : {}),
    }
  })
  const first = normalized[0]!
  if (first.frame !== 0) {
    normalized.unshift({ frame: 0, speed: first.speed })
  }
  const last = normalized[normalized.length - 1]!
  if (last.frame !== duration) {
    normalized.push({ frame: duration, speed: last.speed })
  }
  if (hasOverlongRamp(normalized)) return undefined
  return { keys: normalized }
}
