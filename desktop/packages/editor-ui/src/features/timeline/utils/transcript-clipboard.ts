import type { TimelineItem } from '@/types/timeline'
import { rateValue, toRate } from '@/studio/time'
import type { TranscriptToken } from './transcript-edit-model'
import { getMediaSourceFps } from './media-item-frames'
import { timelineToSourceFrames } from './source-calculations'

type MediaItem = Extract<TimelineItem, { type: 'video' | 'audio' }>

function isMediaItem(item: TimelineItem | undefined): item is MediaItem {
  return !!item && (item.type === 'video' || item.type === 'audio')
}

export function buildTranscriptClipboardItems(
  slice: readonly TranscriptToken[],
  itemById: Readonly<Record<string, TimelineItem | undefined>>,
  timelineFps: number,
): TimelineItem[] {
  const allItems = Object.values(itemById).filter((item): item is TimelineItem => Boolean(item))
  const exactTimelineFps = rateValue(toRate(timelineFps))
  const clones: TimelineItem[] = []

  let i = 0
  while (i < slice.length) {
    const first = slice[i]
    if (!first) break
    const itemId = first.itemId

    let j = i
    while (j + 1 < slice.length && slice[j + 1]?.itemId === itemId) j++
    const last = slice[j] ?? first

    const source = itemById[itemId]
    if (isMediaItem(source) && !source.isReversed && !source.speedCurve) {
      const from = first.startFrame
      const durationInFrames = Math.max(1, last.endFrame - first.startFrame)
      const sliceEnd = from + durationInFrames

      const companions = source.linkedGroupId
        ? allItems.filter(
            (item): item is MediaItem =>
              item.id !== source.id &&
              isMediaItem(item) &&
              !item.isReversed &&
              !item.speedCurve &&
              item.linkedGroupId === source.linkedGroupId &&
              item.from < sliceEnd &&
              item.from + item.durationInFrames > from,
          )
        : []
      const pairGroupId = companions.length > 0 ? crypto.randomUUID() : undefined

      const exactSourceFps = rateValue(toRate(getMediaSourceFps(source, timelineFps)))
      const primarySourceStart = Math.round(first.sourceStart * exactSourceFps)
      const primarySourceEnd = Math.max(
        primarySourceStart + 1,
        Math.round(last.sourceEnd * exactSourceFps),
      )

      clones.push({
        ...source,
        id: crypto.randomUUID(),
        from,
        durationInFrames,
        sourceStart: primarySourceStart,
        sourceEnd: primarySourceEnd,
        trimStart: 0,
        trimEnd: 0,
        speedCurve: undefined,
        linkedGroupId: pairGroupId,
      })

      for (const companion of companions) {
        const compFrom = Math.max(from, companion.from)
        const compEnd = Math.min(sliceEnd, companion.from + companion.durationInFrames)
        const compDuration = compEnd - compFrom
        if (compDuration <= 0) continue

        const compSourceFps = rateValue(toRate(getMediaSourceFps(companion, timelineFps)))
        const compSpeed = companion.speed ?? 1
        const offsetFrames = compFrom - companion.from
        const compSourceStart =
          (companion.sourceStart ?? 0) +
          timelineToSourceFrames(offsetFrames, compSpeed, exactTimelineFps, compSourceFps)
        const compSourceSpan = Math.max(
          1,
          timelineToSourceFrames(compDuration, compSpeed, exactTimelineFps, compSourceFps),
        )
        const compSourceEnd = compSourceStart + compSourceSpan

        clones.push({
          ...companion,
          id: crypto.randomUUID(),
          from: compFrom,
          durationInFrames: compDuration,
          sourceStart: compSourceStart,
          sourceEnd: compSourceEnd,
          trimStart: 0,
          trimEnd: 0,
          speedCurve: undefined,
          linkedGroupId: pairGroupId,
        })
      }
    }

    i = j + 1
  }

  return clones
}
