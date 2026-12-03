import {
  MAX_CURVE_SPEED,
  MIN_CURVE_SPEED,
  type SpeedCurve,
  type SpeedKey,
} from './curve'
import { normalizeSpeedCurve } from './normalize'

const DEFAULT_PRESET_PEAK = 4

const DEFAULT_PRESET_RAMP_FRAMES = 15

export const SPEED_PRESET_NAMES = ['ramp-in', 'ramp-out', 'ramp-in-out'] as const

export type SpeedPresetName = (typeof SPEED_PRESET_NAMES)[number]

function presetInputs(durationInFrames: number, peak: number, rampFrames: number): {
  duration: number
  peak: number
  rampFrames: number
} {
  if (!Number.isFinite(durationInFrames) || durationInFrames < 1) {
    throw new RangeError(
      `speedPresetCurve: durationInFrames must be a finite number >= 1, got ${durationInFrames}`,
    )
  }
  const duration = Math.round(durationInFrames)
  const clampedPeak = Number.isFinite(peak)
    ? Math.min(MAX_CURVE_SPEED, Math.max(MIN_CURVE_SPEED, peak))
    : DEFAULT_PRESET_PEAK
  const ramp = Number.isFinite(rampFrames) ? Math.round(rampFrames) : DEFAULT_PRESET_RAMP_FRAMES
  return {
    duration,
    peak: clampedPeak,
    rampFrames: Math.min(Math.max(1, ramp), duration),
  }
}

export function speedPresetCurve(
  preset: SpeedPresetName,
  durationInFrames: number,
  peak: number = DEFAULT_PRESET_PEAK,
  rampFrames: number = DEFAULT_PRESET_RAMP_FRAMES,
): SpeedCurve {
  const { duration, peak: clampedPeak, rampFrames: ramp } = presetInputs(
    durationInFrames,
    peak,
    rampFrames,
  )
  const end = duration
  let keys: SpeedKey[]
  switch (preset) {
    case 'ramp-in':
      keys = [
        { frame: 0, speed: 1 },
        { frame: ramp, speed: clampedPeak },
        { frame: end, speed: clampedPeak },
      ]
      break
    case 'ramp-out':
      keys = [
        { frame: 0, speed: clampedPeak },
        { frame: Math.max(0, end - ramp), speed: clampedPeak },
        { frame: end, speed: 1 },
      ]
      break
    case 'ramp-in-out': {
      const half = Math.max(1, Math.floor(end / 2))
      const inOutRamp = Math.min(ramp, half)
      keys = [
        { frame: 0, speed: 1 },
        { frame: inOutRamp, speed: clampedPeak },
        { frame: Math.max(inOutRamp, end - inOutRamp), speed: clampedPeak },
        { frame: end, speed: 1 },
      ]
      break
    }
    default: {
      const unknown: never = preset
      throw new RangeError(`speedPresetCurve: unknown preset ${String(unknown)}`)
    }
  }
  return normalizeSpeedCurve({ keys }, end)!
}
