import type { TimelineItem } from '@/types/timeline'
import { ratesEqual, toRate } from '@/studio/time'

export const MIN_SPEED = 0.1
export const MAX_SPEED = 16
export const DEFAULT_SPEED = 1
const DEFAULT_TIMELINE_FPS = 30

function normalizeFps(fps: number | undefined, fallback: number): number {
  if (fps === undefined || !Number.isFinite(fps) || fps <= 0) return fallback
  return fps
}

function floorScaledFrames(scaledFrames: number): number {
  if (!(scaledFrames < 0)) return Math.floor(scaledFrames)
  return -Math.floor(-scaledFrames)
}

interface SourceProperties {
  sourceStart: number
  sourceEnd: number | undefined
  sourceDuration: number | undefined
  sourceFps: number | undefined
  speed: number
}

export function getSourceProperties(item: TimelineItem): SourceProperties {
  if (item.type !== 'video' && item.type !== 'audio' && item.type !== 'composition') {
    return {
      sourceStart: 0,
      sourceEnd: undefined,
      sourceDuration: undefined,
      sourceFps: undefined,
      speed: DEFAULT_SPEED,
    }
  }

  return {
    sourceStart: item.sourceStart ?? 0,
    sourceEnd: item.sourceEnd,
    sourceDuration: item.sourceDuration,
    sourceFps: item.sourceFps,
    speed: item.speed ?? DEFAULT_SPEED,
  }
}

export function timelineToSourceFrames(
  timelineFrames: number,
  speed: number,
  timelineFps: number = DEFAULT_TIMELINE_FPS,
  sourceFps: number = timelineFps,
): number {
  const safeTimelineFps = normalizeFps(timelineFps, DEFAULT_TIMELINE_FPS)
  const safeSourceFps = normalizeFps(sourceFps, safeTimelineFps)
  const projectRate = toRate(safeTimelineFps)
  const sourceRate = toRate(safeSourceFps)
  if (speed === 1 && ratesEqual(sourceRate, projectRate)) {
    return timelineFrames
  }
  return floorScaledFrames(
    (timelineFrames * speed * sourceRate.num * projectRate.den) /
      (sourceRate.den * projectRate.num),
  )
}

export function sourceToTimelineFrames(
  sourceFrames: number,
  speed: number,
  sourceFps: number = DEFAULT_TIMELINE_FPS,
  timelineFps: number = sourceFps,
): number {
  const safeSourceFps = normalizeFps(sourceFps, DEFAULT_TIMELINE_FPS)
  const safeTimelineFps = normalizeFps(timelineFps, safeSourceFps)
  const sourceRate = toRate(safeSourceFps)
  const timelineRate = toRate(safeTimelineFps)
  if (speed === 1 && ratesEqual(sourceRate, timelineRate)) {
    return sourceFrames
  }
  return floorScaledFrames(
    (sourceFrames * timelineRate.num * sourceRate.den) /
      (timelineRate.den * sourceRate.num * speed),
  )
}

export interface SourceWindowOverlapMapping {
  overlapStart: number
  overlapEnd: number
  mappedFrom: number
  mappedEnd: number
  mappedDuration: number
  clippedStartFrames: number
  clippedEndFrames: number
  wrapperSpeed: number
  wrapperSourceFps: number
}

export function mapSourceWindowOverlap(params: {
  itemStart: number
  itemDuration: number
  wrapperDuration: number
  wrapperSpeed?: number
  wrapperSourceFps?: number
  wrapperSourceStart: number
  wrapperSourceEnd?: number
  timelineFps: number
  fallbackSourceFps: number
}): SourceWindowOverlapMapping | null {
  const wrapperSpeed = params.wrapperSpeed ?? DEFAULT_SPEED
  const wrapperSourceFps = params.wrapperSourceFps ?? params.fallbackSourceFps
  const wrapperSourceEnd =
    params.wrapperSourceEnd ??
    params.wrapperSourceStart +
      timelineToSourceFrames(
        params.wrapperDuration,
        wrapperSpeed,
        params.timelineFps,
        wrapperSourceFps,
      )
  const itemEnd = params.itemStart + params.itemDuration
  const overlapStart = Math.max(params.itemStart, params.wrapperSourceStart)
  const overlapEnd = Math.min(itemEnd, wrapperSourceEnd)

  if (overlapEnd <= overlapStart) {
    return null
  }

  const mappedFrom = sourceToTimelineFrames(
    overlapStart - params.wrapperSourceStart,
    wrapperSpeed,
    wrapperSourceFps,
    params.timelineFps,
  )
  const mappedEnd = sourceToTimelineFrames(
    overlapEnd - params.wrapperSourceStart,
    wrapperSpeed,
    wrapperSourceFps,
    params.timelineFps,
  )

  return {
    overlapStart,
    overlapEnd,
    mappedFrom,
    mappedEnd,
    mappedDuration: Math.max(1, mappedEnd - mappedFrom),
    clippedStartFrames: overlapStart - params.itemStart,
    clippedEndFrames: itemEnd - overlapEnd,
    wrapperSpeed,
    wrapperSourceFps,
  }
}

export function getAvailableSourceFrames(sourceDuration: number, sourceStart: number): number {
  return Math.max(0, sourceDuration - sourceStart)
}

export function getMaxTimelineDuration(
  sourceDuration: number,
  sourceStart: number,
  speed: number,
  sourceFps: number = DEFAULT_TIMELINE_FPS,
  timelineFps: number = sourceFps,
): number {
  const available = getAvailableSourceFrames(sourceDuration, sourceStart)
  return sourceToTimelineFrames(available, speed, sourceFps, timelineFps)
}

export function getMaxStartExtension(
  sourceStart: number,
  speed: number,
  sourceFps: number = DEFAULT_TIMELINE_FPS,
  timelineFps: number = sourceFps,
): number {
  return sourceToTimelineFrames(sourceStart, speed, sourceFps, timelineFps)
}

export function calculateSpeed(
  sourceDuration: number,
  timelineDuration: number,
  sourceFps: number = DEFAULT_TIMELINE_FPS,
  timelineFps: number = sourceFps,
): number {
  if (timelineDuration <= 0) return DEFAULT_SPEED
  const safeSourceFps = normalizeFps(sourceFps, DEFAULT_TIMELINE_FPS)
  const safeTimelineFps = normalizeFps(timelineFps, safeSourceFps)
  return (sourceDuration * safeTimelineFps) / (timelineDuration * safeSourceFps)
}

export function clampSpeed(speed: number): number {
  return Math.max(MIN_SPEED, Math.min(MAX_SPEED, speed))
}

export function isValidSeekPosition(
  seekFrame: number,
  sourceDuration: number | undefined,
): boolean {
  if (sourceDuration === undefined) return true
  return seekFrame >= 0 && seekFrame < sourceDuration
}

export function isWithinSourceBounds(
  sourceStart: number,
  timelineDuration: number,
  speed: number,
  sourceDuration: number | undefined,
  tolerance: number = 2,
  timelineFps: number = DEFAULT_TIMELINE_FPS,
  sourceFps: number = timelineFps,
): boolean {
  if (sourceDuration === undefined) return true
  const sourceFramesNeeded = timelineToSourceFrames(timelineDuration, speed, timelineFps, sourceFps)
  const sourceEnd = sourceStart + sourceFramesNeeded
  return sourceEnd <= sourceDuration + tolerance
}

export function getSafeTrimBefore(
  trimBefore: number,
  timelineDuration: number,
  speed: number,
  sourceDuration: number | undefined,
  timelineFps: number = DEFAULT_TIMELINE_FPS,
  sourceFps: number = timelineFps,
): number {
  if (sourceDuration === undefined || sourceDuration <= 0) return trimBefore

  const sourceFramesNeeded = timelineToSourceFrames(timelineDuration, speed, timelineFps, sourceFps)
  const maxTrimBefore = Math.max(0, sourceDuration - sourceFramesNeeded)

  return Math.min(trimBefore, maxTrimBefore)
}

export function isMediaItem(item: TimelineItem): item is TimelineItem & {
  type: 'video' | 'audio' | 'composition'
  sourceDuration?: number
  sourceStart?: number
  sourceEnd?: number
  sourceFps?: number
  speed?: number
} {
  return item.type === 'video' || item.type === 'audio' || item.type === 'composition'
}

interface SplitSourceBoundaries {
  left: { sourceEnd: number }
  right: { sourceStart: number; sourceEnd: number }
}

export function calculateSplitSourceBoundaries(
  sourceStart: number,
  leftDuration: number,
  rightDuration: number,
  speed: number,
  timelineFps: number = DEFAULT_TIMELINE_FPS,
  sourceFps: number = timelineFps,
): SplitSourceBoundaries {
  const leftSourceFrames = timelineToSourceFrames(leftDuration, speed, timelineFps, sourceFps)
  const totalSourceFrames = timelineToSourceFrames(
    leftDuration + rightDuration,
    speed,
    timelineFps,
    sourceFps,
  )

  return {
    left: {
      sourceEnd: sourceStart + leftSourceFrames,
    },
    right: {
      sourceStart: sourceStart + leftSourceFrames,
      sourceEnd: sourceStart + totalSourceFrames,
    },
  }
}
