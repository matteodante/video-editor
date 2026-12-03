import {
  compareFractions,
  floorFraction,
  fraction,
  multiplyFractions,
  rateRatio,
  sourceFrameAt as flatSourceFrameAt,
  timelineFramesForSource as flatTimelineFramesForSource,
  toRate,
  type Rate,
} from '@/studio/time'
import { areaAt, constantSpeed, frameAtArea, hasEasedSegments, type SpeedCurve } from './curve'
import { exactAreaAt } from './exact-curve'

export interface SourceFrameSpan {
  readonly startFrame: number
  readonly endFrame: number
}

function assertFrameCount(functionName: string, argumentName: string, value: number): void {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${functionName}: ${argumentName} must be an integer >= 0, got ${value}`)
  }
}

export function sourceFramesAt(
  curve: SpeedCurve,
  timelineFrame: number,
  sourceRate: Rate,
  projectRate: Rate,
): number {
  assertFrameCount('sourceFramesAt', 'timelineFrame', timelineFrame)
  const source = toRate(sourceRate)
  const project = toRate(projectRate)
  return (areaAt(curve, timelineFrame) * source.num * project.den) / (source.den * project.num)
}

export function sourceFrameAt(
  curve: SpeedCurve,
  timelineFrame: number,
  sourceStart: number,
  sourceRate: Rate,
  projectRate: Rate,
): number {
  assertFrameCount('sourceFrameAt', 'timelineFrame', timelineFrame)
  assertFrameCount('sourceFrameAt', 'sourceStart', sourceStart)
  const flatSpeed = constantSpeed(curve)
  if (flatSpeed !== undefined) {
    return flatSourceFrameAt({
      timelineFrame,
      sourceStart,
      speed: flatSpeed,
      sourceRate,
      projectRate,
    })
  }
  const exact = multiplyFractions(
    exactAreaAt(curve, timelineFrame),
    rateRatio(toRate(sourceRate), toRate(projectRate)),
  )
  return sourceStart + Number(floorFraction(exact))
}

export function timelineDurationForSource(
  curve: SpeedCurve,
  sourceFrames: number,
  sourceRate: Rate,
  projectRate: Rate,
): number {
  assertFrameCount('timelineDurationForSource', 'sourceFrames', sourceFrames)
  const flatSpeed = constantSpeed(curve)
  const source = toRate(sourceRate)
  const project = toRate(projectRate)
  if (flatSpeed !== undefined) {
    return (sourceFrames * source.den * project.num) / (source.num * project.den * flatSpeed)
  }
  return frameAtArea(curve, (sourceFrames * source.den * project.num) / (source.num * project.den))
}

export function timelineFramesForSource(
  curve: SpeedCurve,
  sourceFrames: number,
  sourceRate: Rate,
  projectRate: Rate,
): number {
  assertFrameCount('timelineFramesForSource', 'sourceFrames', sourceFrames)
  const flatSpeed = constantSpeed(curve)
  if (flatSpeed !== undefined) {
    return flatTimelineFramesForSource(sourceFrames, sourceRate, projectRate, flatSpeed)
  }
  const estimate = Math.ceil(
    timelineDurationForSource(curve, sourceFrames, sourceRate, projectRate),
  )
  return hasEasedSegments(curve)
    ? settledFrames(curve, estimate, sourceFrames, sourceRate, projectRate)
    : estimate
}

function settledFrames(
  curve: SpeedCurve,
  estimate: number,
  sourceFrames: number,
  sourceRate: Rate,
  projectRate: Rate,
): number {
  const ratio = rateRatio(toRate(sourceRate), toRate(projectRate))
  const target = fraction(sourceFrames)
  const reaches = (frames: number): boolean =>
    compareFractions(multiplyFractions(exactAreaAt(curve, frames), ratio), target) >= 0
  let frames = Math.max(0, estimate)
  while (!reaches(frames)) frames += 1
  while (frames > 0 && reaches(frames - 1)) frames -= 1
  return frames
}

export function sourceSpanCoveredBy(
  curve: SpeedCurve,
  timelineFrame: number,
  sourceStart: number,
  sourceRate: Rate,
  projectRate: Rate,
): SourceFrameSpan {
  assertFrameCount('sourceSpanCoveredBy', 'timelineFrame', timelineFrame)
  assertFrameCount('sourceSpanCoveredBy', 'sourceStart', sourceStart)
  return {
    startFrame: sourceStart + sourceFramesAt(curve, timelineFrame, sourceRate, projectRate),
    endFrame: sourceStart + sourceFramesAt(curve, timelineFrame + 1, sourceRate, projectRate),
  }
}
