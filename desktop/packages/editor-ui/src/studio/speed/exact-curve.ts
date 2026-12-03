import {
  addFractions,
  exactSpeed,
  fraction,
  multiplyFractions,
  subtractFractions,
  ZERO_FRACTION,
  type Fraction,
} from '@/studio/time'
import { validateSpeedCurve, type SpeedCurve, type SpeedKey } from './curve'
import { exactEaseArea, exactEaseValue } from './ease'

function assertIntegerFrame(functionName: string, frame: number): void {
  if (!Number.isSafeInteger(frame) || frame < 0) {
    throw new RangeError(`${functionName}: frame must be an integer >= 0, got ${frame}`)
  }
}

interface ExactSegment {
  readonly ease: SpeedKey['ease'] & string
  readonly start: Fraction
  readonly delta: Fraction
  readonly parentLength: number
  readonly offset: number
  readonly length: number
}

function exactSegmentBetween(startKey: SpeedKey, endKey: SpeedKey): ExactSegment {
  const length = endKey.frame - startKey.frame
  const ease = startKey.ease ?? 'linear'
  const slice = ease === 'linear' ? undefined : startKey.easeSlice
  const start = exactSpeed(slice ? slice.from : startKey.speed)
  const end = exactSpeed(slice ? slice.to : endKey.speed)
  return {
    ease,
    start,
    delta: subtractFractions(end, start),
    parentLength: slice ? slice.length : length,
    offset: slice ? slice.offset : 0,
    length,
  }
}

function rampArea(segment: ExactSegment, t: number): Fraction {
  return addFractions(
    multiplyFractions(segment.start, fraction(t)),
    multiplyFractions(segment.delta, exactEaseArea(segment.ease, t, segment.parentLength)),
  )
}

function segmentArea(segment: ExactSegment, offset: number): Fraction {
  if (segment.offset === 0) return rampArea(segment, offset)
  return subtractFractions(
    rampArea(segment, segment.offset + offset),
    rampArea(segment, segment.offset),
  )
}

export function exactAreaAt(curve: SpeedCurve, frame: number): Fraction {
  validateSpeedCurve(curve)
  assertIntegerFrame('exactAreaAt', frame)
  const { keys } = curve
  let area = ZERO_FRACTION
  let startKey = keys[0]!
  for (let index = 1; index < keys.length; index++) {
    const key = keys[index]!
    const segment = exactSegmentBetween(startKey, key)
    if (frame <= key.frame) {
      return addFractions(area, segmentArea(segment, frame - startKey.frame))
    }
    area = addFractions(area, segmentArea(segment, segment.length))
    startKey = key
  }
  return addFractions(
    area,
    multiplyFractions(exactSpeed(startKey.speed), fraction(frame - startKey.frame)),
  )
}

export function exactSpeedAt(curve: SpeedCurve, frame: number): Fraction {
  validateSpeedCurve(curve)
  assertIntegerFrame('exactSpeedAt', frame)
  const { keys } = curve
  let startKey = keys[0]!
  for (let index = 1; index < keys.length; index++) {
    const key = keys[index]!
    if (frame <= key.frame) {
      if (frame === key.frame) return exactSpeed(key.speed)
      const segment = exactSegmentBetween(startKey, key)
      return addFractions(
        segment.start,
        multiplyFractions(
          segment.delta,
          exactEaseValue(segment.ease, segment.offset + (frame - startKey.frame), segment.parentLength),
        ),
      )
    }
    startKey = key
  }
  return exactSpeed(startKey.speed)
}
