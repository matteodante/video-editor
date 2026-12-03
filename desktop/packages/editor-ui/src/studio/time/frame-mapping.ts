import { ceilFraction, exactSpeed, floorScaledFrames, fraction } from './exact'
import { ratesEqual, toRate, type Rate } from './rate'

export interface SourceFrameQuery {
  timelineFrame: number
  sourceStart: number
  speed: number
  sourceRate: Rate
  projectRate: Rate
}

function assertFrameCount(functionName: string, argumentName: string, value: number): void {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${functionName}: ${argumentName} must be an integer >= 0, got ${value}`)
  }
}

function assertSpeed(functionName: string, value: number): void {
  if (!Number.isFinite(value) || value <= 0) {
    throw new RangeError(`${functionName}: speed must be a finite number > 0, got ${value}`)
  }
}

export function sourceFrameAt(query: SourceFrameQuery): number {
  const { timelineFrame, sourceStart, speed } = query
  assertFrameCount('sourceFrameAt', 'timelineFrame', timelineFrame)
  assertFrameCount('sourceFrameAt', 'sourceStart', sourceStart)
  assertSpeed('sourceFrameAt', speed)
  const sourceRate = toRate(query.sourceRate)
  const projectRate = toRate(query.projectRate)
  if (speed === 1 && ratesEqual(sourceRate, projectRate)) {
    return sourceStart + timelineFrame
  }
  return sourceStart + floorScaledFrames(timelineFrame, exactSpeed(speed), sourceRate, projectRate)
}

export function sourceTimeAt(query: SourceFrameQuery): number {
  const sourceFrame = sourceFrameAt(query)
  const sourceRate = toRate(query.sourceRate)
  return (sourceFrame * sourceRate.den) / sourceRate.num
}

export function timelineFramesForSource(
  sourceFrames: number,
  sourceRate: Rate,
  projectRate: Rate,
  speed: number,
): number {
  assertFrameCount('timelineFramesForSource', 'sourceFrames', sourceFrames)
  assertSpeed('timelineFramesForSource', speed)
  const source = toRate(sourceRate)
  const project = toRate(projectRate)
  if (speed === 1 && ratesEqual(source, project)) {
    return sourceFrames
  }
  const exact = exactSpeed(speed)
  return Number(
    ceilFraction(
      fraction(
        BigInt(sourceFrames) * BigInt(source.den) * BigInt(project.num) * exact.den,
        BigInt(source.num) * BigInt(project.den) * exact.num,
      ),
    ),
  )
}
