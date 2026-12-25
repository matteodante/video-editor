import type { TimelineItem } from '@/types/timeline'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { clipSourcePosition, mappedSpeedCurve } from '@/studio/speed'
import { frameToSeconds, rateValue, toRate } from '@/studio/time'
import { timelineToSourceFrames } from './source-calculations'

function lookupMediaFps(mediaId: string | undefined): number | undefined {
  if (!mediaId) return undefined
  const fps = useMediaLibraryStore.getState().mediaById[mediaId]?.fps
  return typeof fps === 'number' && Number.isFinite(fps) && fps > 0 ? fps : undefined
}

export function getMediaSourceFps(item: TimelineItem, timelineFps: number): number {
  if (item.type !== 'video' && item.type !== 'audio' && item.type !== 'composition') {
    return timelineFps
  }
  if (item.sourceFps !== undefined) return item.sourceFps
  const mediaId = item.type === 'composition' ? undefined : item.mediaId
  return lookupMediaFps(mediaId) ?? timelineFps
}

function getMediaSpeed(item: TimelineItem): number {
  return item.type === 'video' || item.type === 'audio' || item.type === 'composition'
    ? (item.speed ?? 1)
    : 1
}

/**
 * Binary-searches `clipSourcePosition` to find the first timeline frame where `item` reaches
 * `sourceSeconds`. Used directly by scene-cut splitting and by `sourceSecondsToTimelineFrame`
 * for speed-ramped clips.
 */
export function findTimelineFrameBySourcePosition(
  item: TimelineItem,
  sourceSeconds: number,
  timelineFps: number,
  options?: { clampOutOfBounds?: boolean },
): number {
  const sourceFps = getMediaSourceFps(item, timelineFps)
  const timing = { ...item, sourceFps }
  const target = Math.round(sourceSeconds * rateValue(toRate(sourceFps)))
  const isReversed = item.type === 'video' && item.isReversed === true
  const clamp = options?.clampOutOfBounds ?? false

  if (!clamp) {
    const startFrame = clipSourcePosition(timing, 0, timelineFps).frame
    const endFrame = clipSourcePosition(timing, item.durationInFrames, timelineFps).frame
    if (isReversed) {
      if (target > startFrame) return item.from - 1
      if (target <= endFrame) return item.from + item.durationInFrames
    } else {
      if (target < startFrame) return item.from - 1
      if (target >= endFrame) return item.from + item.durationInFrames
    }
  }

  const isPast = (frame: number) => {
    const shown = clipSourcePosition(timing, frame, timelineFps).frame
    return isReversed ? shown < target : shown >= target
  }
  let first = 0
  let end = item.durationInFrames
  while (first < end) {
    const middle = Math.floor((first + end) / 2)
    if (isPast(middle)) end = middle
    else first = middle + 1
  }
  return item.from + first
}

export function sourceSecondsToTimelineFrame(
  item: TimelineItem,
  sourceSeconds: number,
  timelineFps: number,
): number {
  if (mappedSpeedCurve(item) !== undefined) {
    return findTimelineFrameBySourcePosition(item, sourceSeconds, timelineFps)
  }
  const sourceRate = toRate(getMediaSourceFps(item, timelineFps))
  const timelineRate = toRate(timelineFps)
  const exactSourceFps = rateValue(sourceRate)
  const exactTimelineFps = rateValue(timelineRate)
  const speed = getMediaSpeed(item)
  const sourceStart = item.type === 'video' || item.type === 'audio' ? (item.sourceStart ?? 0) : 0
  const sourceEnd =
    item.type === 'video' || item.type === 'audio'
      ? (item.sourceEnd ??
        sourceStart +
          timelineToSourceFrames(
            item.durationInFrames,
            speed,
            exactTimelineFps,
            exactSourceFps,
          ))
      : sourceStart
  const anchorSeconds = item.isReversed
    ? frameToSeconds(sourceRate, sourceEnd)
    : frameToSeconds(sourceRate, sourceStart)
  const deltaSeconds = item.isReversed
    ? anchorSeconds - sourceSeconds
    : sourceSeconds - anchorSeconds
  const timelineDelta = (deltaSeconds * exactTimelineFps) / speed
  return Math.round(item.from + timelineDelta)
}

export function getItemSourceSpanSeconds(
  item: TimelineItem,
  timelineFps: number,
): { start: number; end: number } | null {
  if (item.type !== 'video' && item.type !== 'audio') return null
  const sourceFps = getMediaSourceFps(item, timelineFps)
  const sourceRate = toRate(sourceFps)
  const timelineRate = toRate(timelineFps)
  const exactSourceFps = rateValue(sourceRate)
  const exactTimelineFps = rateValue(timelineRate)
  const sourceStart = item.sourceStart ?? 0
  const sourceEnd =
    item.sourceEnd ??
    (mappedSpeedCurve(item) !== undefined
      ? clipSourcePosition({ ...item, sourceFps }, item.durationInFrames, timelineFps).frame
      : sourceStart +
        timelineToSourceFrames(
          item.durationInFrames,
          getMediaSpeed(item),
          exactTimelineFps,
          exactSourceFps,
        ))
  return {
    start: frameToSeconds(sourceRate, sourceStart),
    end: frameToSeconds(sourceRate, sourceEnd),
  }
}
