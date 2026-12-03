import { type SpeedCurve, type SpeedKey } from '@/studio/speed/curve'

export const SMOOTH_EDIT_DEFAULTS = { peak: 4, slow: 0.45, zoom: 0.2 } as const

export const SMOOTH_EDIT_PEAK_RANGE = { min: 1, max: 10 } as const

export const SMOOTH_EDIT_SLOW_RANGE = { min: 0.1, max: 1 } as const

export const SMOOTH_EDIT_ZOOM_RANGE = { min: 0, max: 1 } as const

export const SMOOTH_EDIT_MIN_FRAMES = 4

const SLOW_START_SHARE = 0.3
const SLOW_END_SHARE = 0.7

function toHundredth(speed: number): number {
  return Math.round(speed * 100) / 100
}

export function smoothEditCurve(durationInFrames: number, peak: number, slow: number): SpeedCurve {
  const duration = Math.round(durationInFrames)
  if (!Number.isFinite(durationInFrames) || duration < SMOOTH_EDIT_MIN_FRAMES) {
    throw new RangeError(
      `smoothEditCurve: durationInFrames must be at least ${SMOOTH_EDIT_MIN_FRAMES}, got ${durationInFrames}`,
    )
  }
  const slowStart = Math.max(1, Math.round(duration * SLOW_START_SHARE))
  const slowEnd = Math.min(duration - 1, Math.max(slowStart + 1, Math.round(duration * SLOW_END_SHARE)))
  const keys: SpeedKey[] = [
    { frame: 0, speed: toHundredth(peak), ease: 'smooth' },
    { frame: slowStart, speed: toHundredth(slow) },
    { frame: slowEnd, speed: toHundredth(slow), ease: 'smooth' },
    { frame: duration, speed: toHundredth(peak) },
  ]
  return { keys }
}
