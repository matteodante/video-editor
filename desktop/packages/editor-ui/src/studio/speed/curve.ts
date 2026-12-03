import {
  easeIntegral,
  easeValue,
  isSpeedEase,
  type SpeedEase,
  type SpeedEaseSlice,
} from './ease'

export const MIN_CURVE_SPEED = 0.1

export const MAX_CURVE_SPEED = 10

export interface SpeedKey {
  readonly frame: number
  readonly speed: number
  readonly ease?: SpeedEase
  readonly easeSlice?: SpeedEaseSlice
}

export interface SpeedCurve {
  readonly keys: readonly SpeedKey[]
}

interface ValidatedSpeedCurve {
  readonly keys: readonly SpeedKey[]
  readonly first: SpeedKey
  readonly last: SpeedKey
}

function assertFiniteNonNegative(functionName: string, argumentName: string, value: number): void {
  if (!Number.isFinite(value) || value < 0) {
    throw new RangeError(
      `${functionName}: ${argumentName} must be a finite number >= 0, got ${value}`,
    )
  }
}

function checkedFrame(
  functionName: string,
  index: number,
  frame: number,
  previousFrame: number,
): void {
  if (!Number.isSafeInteger(frame) || frame < 0) {
    throw new RangeError(
      `${functionName}: keys[${index}].frame must be an integer >= 0, got ${frame}`,
    )
  }
  if (index === 0) {
    if (frame !== 0) {
      throw new RangeError(`${functionName}: keys[0].frame must be 0, got ${frame}`)
    }
    return
  }
  if (frame <= previousFrame) {
    throw new RangeError(
      `${functionName}: keys[${index}].frame must be greater than keys[${index - 1}].frame ` +
        `(${previousFrame}), got ${frame}`,
    )
  }
}

function checkedSpeed(functionName: string, index: number, speed: number): void {
  if (!Number.isFinite(speed) || speed < MIN_CURVE_SPEED || speed > MAX_CURVE_SPEED) {
    throw new RangeError(
      `${functionName}: keys[${index}].speed must be within ` +
        `${MIN_CURVE_SPEED}..${MAX_CURVE_SPEED}, got ${speed}`,
    )
  }
}

function checkedEase(functionName: string, index: number, key: SpeedKey): void {
  if (key.ease !== undefined && !isSpeedEase(key.ease)) {
    throw new RangeError(
      `${functionName}: keys[${index}].ease must be one of linear, smooth, ease-in, ease-out, ` +
        `got ${String(key.ease)}`,
    )
  }
}

function checkedSlice(
  functionName: string,
  index: number,
  key: SpeedKey,
  segmentLength: number,
): void {
  const slice = key.easeSlice
  if (slice === undefined) return
  const where = `keys[${index}].easeSlice`
  if (key.ease === undefined || key.ease === 'linear') {
    throw new RangeError(`${functionName}: ${where} needs keys[${index}].ease to be eased`)
  }
  if (
    !Number.isSafeInteger(slice.offset) ||
    !Number.isSafeInteger(slice.length) ||
    slice.offset < 0 ||
    slice.length < 1 ||
    slice.offset + segmentLength > slice.length
  ) {
    throw new RangeError(
      `${functionName}: ${where} must put ${segmentLength} frames inside its ramp, ` +
        `got offset ${slice.offset} of length ${slice.length}`,
    )
  }
  checkedSpeed(functionName, index, slice.from)
  checkedSpeed(functionName, index, slice.to)
}

function checkedCurve(curve: SpeedCurve, functionName: string): ValidatedSpeedCurve {
  if (!Array.isArray(curve.keys)) {
    throw new RangeError(`${functionName}: curve.keys must be an array of speed keys`)
  }
  const { keys } = curve
  let first: SpeedKey | undefined
  let last: SpeedKey | undefined
  let previousFrame = -1
  for (const [index, key] of keys.entries()) {
    checkedFrame(functionName, index, key.frame, previousFrame)
    checkedSpeed(functionName, index, key.speed)
    checkedEase(functionName, index, key)
    if (index > 0) {
      checkedSlice(functionName, index - 1, keys[index - 1]!, key.frame - previousFrame)
    }
    if (index === 0) {
      first = key
    }
    last = key
    previousFrame = key.frame
  }
  if (first === undefined || last === undefined) {
    throw new RangeError(`${functionName}: curve.keys must hold at least one key`)
  }
  return { keys, first, last }
}

interface Segment {
  readonly ease: SpeedEase
  readonly startSpeed: number
  readonly speedDelta: number
  readonly length: number
  readonly parentLength: number
  readonly offset: number
}

function segmentBetween(start: SpeedKey, end: SpeedKey): Segment {
  const length = end.frame - start.frame
  const ease = start.ease ?? 'linear'
  if (ease === 'linear') {
    return {
      ease,
      startSpeed: start.speed,
      speedDelta: end.speed - start.speed,
      length,
      parentLength: length,
      offset: 0,
    }
  }
  const slice = start.easeSlice
  if (slice === undefined) {
    return {
      ease,
      startSpeed: start.speed,
      speedDelta: end.speed - start.speed,
      length,
      parentLength: length,
      offset: 0,
    }
  }
  return {
    ease,
    startSpeed: slice.from,
    speedDelta: slice.to - slice.from,
    length,
    parentLength: slice.length,
    offset: slice.offset,
  }
}

function rampArea(segment: Segment, t: number): number {
  const { startSpeed, speedDelta, parentLength, ease } = segment
  return t * startSpeed + speedDelta * parentLength * easeIntegral(ease, t / parentLength)
}

function segmentArea(segment: Segment, offset: number): number {
  if (segment.ease === 'linear') {
    return (
      offset * segment.startSpeed +
      (segment.speedDelta * offset * offset) / (2 * segment.length)
    )
  }
  if (segment.offset === 0) return rampArea(segment, offset)
  return rampArea(segment, segment.offset + offset) - rampArea(segment, segment.offset)
}

function segmentOffsetForArea(segment: Segment, area: number): number {
  const { startSpeed, speedDelta, length } = segment
  if (segment.ease === 'linear') {
    if (speedDelta === 0) {
      return area / startSpeed
    }
    const root = Math.sqrt(startSpeed * startSpeed + (2 * area * speedDelta) / length)
    return (2 * area) / (startSpeed + root)
  }
  let low = 0
  let high = length
  for (let step = 0; step < 64; step++) {
    const middle = (low + high) / 2
    if (segmentArea(segment, middle) < area) {
      low = middle
    } else {
      high = middle
    }
  }
  return (low + high) / 2
}

function areaOf(keys: readonly SpeedKey[], first: SpeedKey, frame: number): number {
  let area = 0
  let start = first
  for (const [index, key] of keys.entries()) {
    if (index === 0) {
      continue
    }
    const segment = segmentBetween(start, key)
    if (frame <= key.frame) {
      return area + segmentArea(segment, frame - start.frame)
    }
    area += segmentArea(segment, segment.length)
    start = key
  }
  return area + (frame - start.frame) * start.speed
}

export function validateSpeedCurve(curve: SpeedCurve): void {
  checkedCurve(curve, 'validateSpeedCurve')
}

export function areaAt(curve: SpeedCurve, frame: number): number {
  const { keys, first } = checkedCurve(curve, 'areaAt')
  assertFiniteNonNegative('areaAt', 'frame', frame)
  return areaOf(keys, first, frame)
}

export function frameAtArea(curve: SpeedCurve, area: number): number {
  const { keys, first } = checkedCurve(curve, 'frameAtArea')
  assertFiniteNonNegative('frameAtArea', 'area', area)
  let consumed = 0
  let start = first
  for (const [index, key] of keys.entries()) {
    if (index === 0) {
      continue
    }
    const segment = segmentBetween(start, key)
    const endArea = consumed + segmentArea(segment, segment.length)
    if (area <= endArea) {
      return start.frame + segmentOffsetForArea(segment, area - consumed)
    }
    consumed = endArea
    start = key
  }
  return start.frame + (area - consumed) / start.speed
}

function segmentSpeedAt(segment: Segment, offset: number): number {
  if (segment.ease === 'linear') {
    return segment.startSpeed + (offset / segment.length) * segment.speedDelta
  }
  const shape = easeValue(segment.ease, (segment.offset + offset) / segment.parentLength)
  return segment.startSpeed + segment.speedDelta * shape
}

export function speedAt(curve: SpeedCurve, frame: number): number {
  const { keys, first } = checkedCurve(curve, 'speedAt')
  assertFiniteNonNegative('speedAt', 'frame', frame)
  let start = first
  for (const [index, key] of keys.entries()) {
    if (index === 0) {
      continue
    }
    if (frame <= key.frame) {
      if (frame === key.frame) {
        return key.speed
      }
      return segmentSpeedAt(segmentBetween(start, key), frame - start.frame)
    }
    start = key
  }
  return start.speed
}

export function averageSpeed(curve: SpeedCurve): number {
  const { keys, first, last } = checkedCurve(curve, 'averageSpeed')
  if (last.frame === 0) {
    return first.speed
  }
  return areaOf(keys, first, last.frame) / last.frame
}

export function constantSpeed(curve: SpeedCurve): number | undefined {
  const { keys, first } = checkedCurve(curve, 'constantSpeed')
  for (const key of keys) {
    if (key.speed !== first.speed) {
      return undefined
    }
    if (key.easeSlice !== undefined && key.easeSlice.from !== key.easeSlice.to) {
      return undefined
    }
  }
  return first.speed
}

export function hasEasedSegments(curve: SpeedCurve): boolean {
  const { keys } = checkedCurve(curve, 'hasEasedSegments')
  return keys.slice(0, -1).some((key) => key.ease !== undefined && key.ease !== 'linear')
}
