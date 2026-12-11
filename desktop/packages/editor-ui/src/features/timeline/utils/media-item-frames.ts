import type { TimelineItem } from '@/types/timeline'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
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

export function sourceSecondsToTimelineFrame(
  item: TimelineItem,
  sourceSeconds: number,
  timelineFps: number,
): number {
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
  const sourceRate = toRate(getMediaSourceFps(item, timelineFps))
  const timelineRate = toRate(timelineFps)
  const exactSourceFps = rateValue(sourceRate)
  const exactTimelineFps = rateValue(timelineRate)
  const sourceStart = item.sourceStart ?? 0
  const sourceFrames = timelineToSourceFrames(
    item.durationInFrames,
    getMediaSpeed(item),
    exactTimelineFps,
    exactSourceFps,
  )
  const sourceEnd = item.sourceEnd ?? sourceStart + sourceFrames
  return {
    start: frameToSeconds(sourceRate, sourceStart),
    end: frameToSeconds(sourceRate, sourceEnd),
  }
}
