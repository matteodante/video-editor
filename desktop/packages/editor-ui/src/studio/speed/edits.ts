import {
  addFractions,
  exactSpeed,
  floorFraction,
  floorScaledFrames,
  fraction,
  fractionalPart,
  fractionToNumber,
  multiplyFractions,
  rateRatio,
  subtractFractions,
  divideFractions,
  type Rate,
} from '@/studio/time'
import { averageSpeed, constantSpeed, MAX_CURVE_SPEED, MIN_CURVE_SPEED } from './curve'
import type { SpeedCurve, SpeedKey } from './curve'
import { coalesceEaseSlices, easeFieldsForWindow, scaledEaseFields } from './ease-cut'
import { exactAreaAt, exactSpeedAt } from './exact-curve'
import { normalizeSpeedCurve } from './normalize'
import {
  clipRates,
  clipSourceBase,
  clipSourceOffset,
  mappedSpeedCurve,
  type ClipTiming,
} from './position'
import { remainderFraction, toSourceRemainder, type SourceRemainder } from './remainder'

export interface EditableClip extends ClipTiming {
  readonly durationInFrames: number
  readonly compositionId?: string
  readonly sourceDuration?: number
}

export interface ClipTimingUpdate {
  sourceStart?: number
  sourceEnd?: number
  speed?: number
  speedCurve?: SpeedCurve
  sourceFrameOffset?: SourceRemainder
}

export interface SplitTiming {
  readonly left: ClipTimingUpdate
  readonly right: ClipTimingUpdate
}

export interface RateStretchOptions {
  readonly keepSpeedCurve?: boolean
  readonly rippleOverlapOnly?: boolean
}

function hasExactTiming(clip: EditableClip): boolean {
  return (
    clip.type === 'video' &&
    clip.isReversed !== true &&
    clip.compositionId === undefined
  )
}

export function speedOfCurve(curve: SpeedCurve): number {
  return constantSpeed(curve) ?? averageSpeed(curve)
}

function cutSpeed(curve: SpeedCurve, frame: number): number {
  const last = curve.keys[curve.keys.length - 1]!
  if (frame >= last.frame) return last.speed
  const onKey = curve.keys.find((key) => key.frame === frame)
  if (onKey !== undefined) return onKey.speed
  return fractionToNumber(exactSpeedAt(curve, frame))
}

export function windowSpeedCurve(
  curve: SpeedCurve,
  fromFrame: number,
  toFrame: number,
): SpeedCurve {
  const from = Math.round(fromFrame)
  const to = Math.round(toFrame)
  const length = Math.max(1, to - from)
  const inner = curve.keys.filter((key) => key.frame > from && key.frame < to)
  const cutFrames = [from, ...inner.map((key) => key.frame), to]
  const keys: SpeedKey[] = [
    { frame: 0, speed: cutSpeed(curve, from) },
    ...inner.map((key) => ({ frame: key.frame - from, speed: key.speed })),
    { frame: length, speed: cutSpeed(curve, to) },
  ].map((key, index) =>
    index < cutFrames.length - 1
      ? { ...key, ...easeFieldsForWindow(curve, cutFrames[index]!, cutFrames[index + 1]!) }
      : key,
  )
  return normalizeSpeedCurve({ keys }, length) ?? curve
}

function extendSpeedCurveStart(curve: SpeedCurve, frames: number, duration: number): SpeedCurve {
  const keys: SpeedKey[] = [
    { frame: 0, speed: curve.keys[0]!.speed },
    ...curve.keys.map((key) => ({ ...key, frame: key.frame + frames })),
  ]
  return normalizeSpeedCurve({ keys }, duration) ?? curve
}

export function stretchSpeedCurve(
  curve: SpeedCurve,
  fromDuration: number,
  toDuration: number,
): SpeedCurve | undefined {
  const factor = toDuration / fromDuration
  const keys: SpeedKey[] = []
  for (const key of curve.keys) {
    const speed = key.speed / factor
    if (!(speed >= MIN_CURVE_SPEED && speed <= MAX_CURVE_SPEED)) return undefined
    keys.push({
      frame: key.frame * factor,
      speed: Math.round(speed * 100) / 100,
      ...scaledEaseFields(key, factor, factor),
    })
  }
  return normalizeSpeedCurve({ keys }, toDuration)
}

function placePartKeys(keys: SpeedKey[], curve: SpeedCurve, offset: number): void {
  for (const key of curve.keys) {
    const frame = offset + key.frame
    const previous = keys[keys.length - 1]
    if (previous === undefined || frame > previous.frame) {
      keys.push({ ...key, frame })
    } else if (key.speed !== previous.speed) {
      keys.push({ ...key, frame: previous.frame + 1 })
    } else {
      keys[keys.length - 1] = { ...key, frame: previous.frame }
    }
  }
}

function joinSpeedCurves(
  parts: readonly (EditableClip & { readonly from: number })[],
  totalDuration: number,
  firstFrom: number,
): SpeedCurve | undefined {
  if (!parts.some((part) => mappedSpeedCurve(part) !== undefined)) return undefined
  const keys: SpeedKey[] = []
  for (const part of parts) {
    const curve =
      mappedSpeedCurve(part) ??
      normalizeSpeedCurve(
        { keys: [{ frame: 0, speed: part.speed ?? 1 }] },
        Math.round(part.durationInFrames),
      )
    if (curve === undefined) continue
    placePartKeys(keys, curve, Math.round(part.from) - Math.round(firstFrom))
  }
  const joined = normalizeSpeedCurve({ keys }, totalDuration)
  return joined === undefined ? undefined : { keys: coalesceEaseSlices(joined.keys) }
}

function splitPosition(
  base: number,
  offset: ReturnType<typeof clipSourceOffset>,
): {
  sourceStart: number
  sourceFrameOffset: SourceRemainder | undefined
} {
  return {
    sourceStart: base + Number(floorFraction(offset)),
    sourceFrameOffset: toSourceRemainder(fractionalPart(offset)),
  }
}

function sourceEndAt(clip: EditableClip, clipFrame: number, projectFps: number | Rate): number {
  return clipSourceBase(clip) + Number(floorFraction(clipSourceOffset(clip, clipFrame, projectFps)))
}

function windowTiming(
  clip: EditableClip,
  fromFrame: number,
  duration: number,
  projectFps: number | Rate,
): ClipTimingUpdate {
  const from = Math.round(fromFrame)
  const to = from + Math.max(1, Math.round(duration))
  const update: ClipTimingUpdate = {
    ...splitPosition(clipSourceBase(clip), clipSourceOffset(clip, from, projectFps)),
    sourceEnd:
      to === Math.round(clip.durationInFrames) && clip.sourceEnd !== undefined
        ? clip.sourceEnd
        : sourceEndAt(clip, to, projectFps),
  }
  const curve = mappedSpeedCurve(clip)
  if (curve === undefined) return update
  const windowed = windowSpeedCurve(curve, from, to)
  return { ...update, speedCurve: windowed, speed: speedOfCurve(windowed) }
}

export function windowClipTiming(
  clip: EditableClip,
  fromFrame: number,
  duration: number,
  projectFps: number | Rate,
): ClipTimingUpdate | null {
  return hasExactTiming(clip) ? windowTiming(clip, fromFrame, duration, projectFps) : null
}

export function splitClipTiming(
  clip: EditableClip,
  leftDuration: number,
  projectFps: number | Rate,
): SplitTiming | null {
  if (!hasExactTiming(clip)) return null
  const left = Math.round(leftDuration)
  const total = Math.round(clip.durationInFrames)
  return {
    left: windowTiming(clip, 0, left, projectFps),
    right: windowTiming(clip, left, total - left, projectFps),
  }
}

export function splitReversedVideoTiming(
  clip: EditableClip,
  leftDuration: number,
  projectFps: number | Rate,
): SplitTiming | null {
  if (clip.type !== 'video' || clip.isReversed !== true || clip.compositionId !== undefined) {
    return null
  }
  const left = Math.round(leftDuration)
  const total = Math.round(clip.durationInFrames)
  const baseStart = clip.sourceStart ?? 0
  const { sourceRate, projectRate } = clipRates(clip, projectFps)
  const speed = exactSpeed(clip.speed ?? 1)
  const origEnd = Math.floor(
    clip.sourceEnd ??
      clipSourceBase(clip) + floorScaledFrames(total, speed, sourceRate, projectRate),
  )
  const delta = clipSourceOffset(clip, left, projectFps)
  const whole = Number(floorFraction(delta))
  const rest = fractionalPart(delta)
  const rightEnd = Math.max(0, origEnd - whole)
  const leftStart = Math.max(0, Math.floor(origEnd - fractionToNumber(delta)))
  return {
    left: {
      sourceStart: leftStart,
      sourceEnd: origEnd,
      sourceFrameOffset: clip.sourceFrameOffset,
    },
    right: {
      sourceStart: baseStart,
      sourceEnd: rightEnd,
      sourceFrameOffset: toSourceRemainder(rest),
    },
  }
}

export function trimReversedVideoTiming(
  clip: EditableClip,
  handle: 'start' | 'end',
  amount: number,
  projectFps: number | Rate,
): ClipTimingUpdate | null {
  if (clip.type !== 'video' || clip.isReversed !== true || clip.compositionId !== undefined) {
    return null
  }
  const deltaFrames = Math.round(amount)
  const total = Math.round(clip.durationInFrames)
  const baseStart = Math.floor(clip.sourceStart ?? 0)
  const { sourceRate, projectRate } = clipRates(clip, projectFps)
  const speed = exactSpeed(clip.speed ?? 1)
  const origEnd = Math.floor(
    clip.sourceEnd ??
      clipSourceBase(clip) + floorScaledFrames(total, speed, sourceRate, projectRate),
  )
  const step = multiplyFractions(
    multiplyFractions(speed, fraction(deltaFrames)),
    rateRatio(sourceRate, projectRate),
  )
  if (handle === 'start') {
    const offset = addFractions(remainderFraction(clip.sourceFrameOffset), step)
    const whole = Number(floorFraction(offset))
    const rest = fractionalPart(offset)
    const nextEnd = origEnd - whole
    if (clip.sourceDuration !== undefined && nextEnd >= clip.sourceDuration) {
      return {
        sourceEnd: Math.floor(clip.sourceDuration),
        sourceFrameOffset: undefined,
      }
    }
    if (nextEnd < baseStart + 1) {
      return {
        sourceEnd: baseStart + 1,
        sourceFrameOffset: undefined,
      }
    }
    return {
      sourceEnd: nextEnd,
      sourceFrameOffset: toSourceRemainder(rest),
    }
  }
  const nextStart = Math.max(
    0,
    Math.min(origEnd - 1, Math.floor(baseStart - fractionToNumber(step))),
  )
  return { sourceStart: nextStart }
}

function speedFractionAt(clip: EditableClip, frame: number): ReturnType<typeof exactSpeed> {
  const curve = mappedSpeedCurve(clip)
  return curve === undefined ? exactSpeed(clip.speed ?? 1) : exactSpeedAt(curve, frame)
}

function extendStartTiming(
  clip: EditableClip,
  frames: number,
  projectFps: number | Rate,
): ClipTimingUpdate {
  const { sourceRate, projectRate } = clipRates(clip, projectFps)
  const revealed = multiplyFractions(
    multiplyFractions(speedFractionAt(clip, 0), fraction(frames)),
    rateRatio(sourceRate, projectRate),
  )
  const offset = subtractFractions(remainderFraction(clip.sourceFrameOffset), revealed)
  const start = splitPosition(clipSourceBase(clip), offset)
  const update: ClipTimingUpdate =
    start.sourceStart < 0 ? { sourceStart: 0, sourceFrameOffset: undefined } : start
  const curve = mappedSpeedCurve(clip)
  if (curve === undefined) return update
  const extended = extendSpeedCurveStart(curve, frames, Math.round(clip.durationInFrames) + frames)
  return { ...update, speedCurve: extended, speed: speedOfCurve(extended) }
}

function trimEndTiming(
  clip: EditableClip,
  newDuration: number,
  projectFps: number | Rate,
): ClipTimingUpdate {
  const curve = mappedSpeedCurve(clip)
  const shorter = newDuration < Math.round(clip.durationInFrames)
  const resized =
    curve === undefined
      ? undefined
      : shorter
        ? windowSpeedCurve(curve, 0, newDuration)
        : (normalizeSpeedCurve(curve, newDuration) ?? curve)
  const update: ClipTimingUpdate = {
    sourceEnd: sourceEndAt({ ...clip, speedCurve: resized }, newDuration, projectFps),
  }
  if (resized === undefined) return update
  return { ...update, speedCurve: resized, speed: speedOfCurve(resized) }
}

export function trimClipTiming(
  clip: EditableClip,
  handle: 'start' | 'end',
  amount: number,
  newDuration: number,
  projectFps: number | Rate,
): ClipTimingUpdate | null {
  if (!hasExactTiming(clip)) return null
  const frames = Math.round(amount)
  const duration = Math.max(1, Math.round(newDuration))
  if (frames === 0) return {}
  if (handle === 'start') {
    if (frames < 0) return extendStartTiming(clip, -frames, projectFps)
    const { sourceEnd: _end, ...kept } = windowTiming(clip, frames, duration, projectFps)
    return kept
  }
  if (mappedSpeedCurve(clip) === undefined) return null
  const update = trimEndTiming(clip, duration, projectFps)
  const sourceStart = clipSourceBase(clip)
  const atLeastOne = Math.max(sourceStart + 1, update.sourceEnd!)
  return {
    ...update,
    sourceEnd:
      clip.sourceDuration !== undefined ? Math.min(atLeastOne, clip.sourceDuration) : atLeastOne,
  }
}

function maxTrimExtension(
  clip: EditableClip,
  handle: 'start' | 'end',
  projectFps: number | Rate,
  sourceDuration: number,
): number {
  const { sourceRate, projectRate } = clipRates(clip, projectFps)
  const ratio = rateRatio(sourceRate, projectRate)
  const base = clipSourceBase(clip)
  if (handle === 'start') {
    const before = addFractions(fraction(base), remainderFraction(clip.sourceFrameOffset))
    const perFrame = multiplyFractions(speedFractionAt(clip, 0), ratio)
    return Number(floorFraction(divideFractions(before, perFrame)))
  }
  const duration = Math.round(clip.durationInFrames)
  const left = subtractFractions(
    fraction(sourceDuration - base),
    clipSourceOffset(clip, duration, projectFps),
  )
  const perFrame = multiplyFractions(speedFractionAt(clip, duration), ratio)
  return Number(floorFraction(divideFractions(left, perFrame)))
}

export function clampTrimExtension(
  clip: EditableClip,
  handle: 'start' | 'end',
  trimAmount: number,
  projectFps: number | Rate,
): { clampedAmount: number; maxExtend: number } | null {
  if (!hasExactTiming(clip) || mappedSpeedCurve(clip) === undefined) return null
  if (handle === 'start' ? trimAmount >= 0 : trimAmount <= 0) return null
  if (handle === 'start') {
    const maxExtend = maxTrimExtension(clip, handle, projectFps, 0)
    return { clampedAmount: Math.max(-maxExtend, trimAmount), maxExtend }
  }
  if (clip.sourceDuration === undefined) return null
  const maxExtend = maxTrimExtension(clip, handle, projectFps, clip.sourceDuration)
  return { clampedAmount: Math.min(trimAmount, maxExtend), maxExtend }
}

export function joinClipTiming(
  parts: readonly (EditableClip & { readonly from: number })[],
  totalDuration: number,
): ClipTimingUpdate {
  const first = parts[0]
  if (first === undefined) return {}
  const curve = joinSpeedCurves(parts, Math.round(totalDuration), first.from)
  return curve === undefined ? {} : { speedCurve: curve, speed: speedOfCurve(curve) }
}

export function retimedClip<T extends EditableClip>(
  before: T,
  after: T,
  options: RateStretchOptions | undefined,
  projectFps: number | Rate,
): T {
  const next = { ...after, sourceFrameOffset: undefined, speedCurve: undefined } as T
  const curve = mappedSpeedCurve(before)
  if (curve === undefined || options?.keepSpeedCurve !== true) return next
  const duration = Math.round(after.durationInFrames)
  const stretched = stretchSpeedCurve(curve, Math.round(before.durationInFrames), duration)
  if (stretched === undefined) return before
  const { sourceRate, projectRate } = clipRates(before, projectFps)
  const span = multiplyFractions(
    exactAreaAt(stretched, duration),
    rateRatio(sourceRate, projectRate),
  )
  const end = clipSourceBase(before) + Number(floorFraction(span))
  return {
    ...next,
    speedCurve: stretched,
    speed: speedOfCurve(stretched),
    sourceEnd: before.sourceDuration !== undefined ? Math.min(end, before.sourceDuration) : end,
  }
}
