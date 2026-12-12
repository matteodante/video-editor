import {
  addFractions,
  exactSpeed,
  fraction,
  floorFraction,
  floorScaledFrames,
  multiplyFractions,
  rateRatio,
  toRate,
  type Fraction,
  type Rate,
} from '@/studio/time'
import { areaAt, type SpeedCurve } from './curve'
import { exactAreaAt } from './exact-curve'
import { remainderFraction, sourceRemainderValue, type SourceRemainder } from './remainder'

export interface ClipTiming {
  readonly type?: string
  readonly sourceStart?: number
  readonly sourceEnd?: number
  readonly sourceFps?: number
  readonly speed?: number
  readonly speedCurve?: SpeedCurve
  readonly sourceFrameOffset?: SourceRemainder
  readonly isReversed?: boolean
  readonly durationInFrames?: number
}

export interface ClipSourcePosition {
  readonly frame: number
  readonly position: Fraction
}

export function mappedSpeedCurve(clip: ClipTiming): SpeedCurve | undefined {
  if (clip.isReversed === true) return undefined
  if (clip.type !== undefined && clip.type !== 'video') return undefined
  return clip.speedCurve
}

export function clipRates(
  clip: ClipTiming,
  projectFps: number | Rate,
): { sourceRate: Rate; projectRate: Rate } {
  const projectRate = toRate(projectFps)
  return {
    sourceRate: clip.sourceFps === undefined ? projectRate : toRate(clip.sourceFps),
    projectRate,
  }
}

export function clipSourceBase(clip: ClipTiming): number {
  return Math.max(0, Math.floor(clip.sourceStart ?? 0))
}

function advanceAt(
  clip: ClipTiming,
  clipFrame: number,
  sourceRate: Rate,
  projectRate: Rate,
): Fraction {
  const ratio = rateRatio(sourceRate, projectRate)
  const curve = mappedSpeedCurve(clip)
  if (curve !== undefined && clipFrame >= 0) {
    return multiplyFractions(exactAreaAt(curve, clipFrame), ratio)
  }
  return multiplyFractions(
    multiplyFractions(exactSpeed(clip.speed ?? 1), fraction(clipFrame)),
    ratio,
  )
}

export function clipSourceOffset(
  clip: ClipTiming,
  clipFrame: number,
  projectFps: number | Rate,
): Fraction {
  if (!Number.isSafeInteger(clipFrame)) {
    throw new RangeError(`clipSourcePosition: clipFrame must be an integer, got ${clipFrame}`)
  }
  const { sourceRate, projectRate } = clipRates(clip, projectFps)
  return addFractions(
    remainderFraction(clip.sourceFrameOffset),
    advanceAt(clip, clipFrame, sourceRate, projectRate),
  )
}

export function clipSourcePosition(
  clip: ClipTiming,
  clipFrame: number,
  projectFps: number | Rate,
): ClipSourcePosition {
  const base = clipSourceBase(clip)
  if (clip.isReversed === true) {
    if (!Number.isSafeInteger(clipFrame)) {
      throw new RangeError(`clipSourcePosition: clipFrame must be an integer, got ${clipFrame}`)
    }
    const { sourceRate, projectRate } = clipRates(clip, projectFps)
    const speed = exactSpeed(clip.speed ?? 1)
    const end = Math.floor(
      clip.sourceEnd ??
        base +
          floorScaledFrames(Math.round(clip.durationInFrames ?? 0), speed, sourceRate, projectRate),
    )
    const offset = addFractions(
      remainderFraction(clip.sourceFrameOffset),
      advanceAt(clip, clipFrame, sourceRate, projectRate),
    )
    const frame = end - 1 - Number(floorFraction(offset))
    return { frame, position: fraction(frame) }
  }
  const position = addFractions(fraction(base), clipSourceOffset(clip, clipFrame, projectFps))
  return { frame: Number(floorFraction(position)), position }
}

export function clipSourceOffsetSeconds(
  clip: ClipTiming,
  projectFps: number | Rate,
): ((clipSeconds: number) => number) | undefined {
  if (clip.isReversed === true) return undefined
  const curve = mappedSpeedCurve(clip)
  const remainder = sourceRemainderValue(clip.sourceFrameOffset)
  if (curve === undefined && remainder === 0) return undefined
  const { sourceRate, projectRate } = clipRates(clip, projectFps)
  const remainderSeconds = (remainder * sourceRate.den) / sourceRate.num
  const framesPerSecond = projectRate.num / projectRate.den
  const speed = clip.speed ?? 1
  return (clipSeconds) => {
    if (curve === undefined || !(clipSeconds >= 0)) return remainderSeconds + clipSeconds * speed
    return remainderSeconds + areaAt(curve, clipSeconds * framesPerSecond) / framesPerSecond
  }
}

export function drawnSourceSeconds(params: {
  readonly clipSeconds: number
  readonly effectiveStart: number
  readonly effectiveEnd: number
  readonly speed: number
  readonly isReversed: boolean
  readonly sourceOffsetAt: ((clipSeconds: number) => number) | undefined
}): number {
  const { clipSeconds, effectiveStart, effectiveEnd, speed, isReversed, sourceOffsetAt } = params
  if (isReversed) return effectiveEnd - clipSeconds * speed
  if (sourceOffsetAt !== undefined) return effectiveStart + sourceOffsetAt(clipSeconds)
  return effectiveStart + clipSeconds * speed
}
