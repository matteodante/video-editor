import type { TimelineItem } from '@/types/timeline'
import type { ExportableSequence } from '../deps/timeline-compositions'

export interface ExportRange {
  start: number
  end: number
  duration: number
  selection: { inPoint: number | null; outPoint: number | null }
}

export function findDominantVideoMediaId(items: TimelineItem[]): string | undefined {
  let mediaId: string | undefined
  let longestDuration = -1

  for (const item of items) {
    if (item.type !== 'video' || !item.mediaId) continue
    if (item.durationInFrames > longestDuration) {
      mediaId = item.mediaId
      longestDuration = item.durationInFrames
    }
  }

  return mediaId
}

export function hasInOutRange(inPoint: number | null, outPoint: number | null): boolean {
  return inPoint !== null && outPoint !== null && outPoint > inPoint
}

export function getExportRange(
  seq: Pick<ExportableSequence, 'durationFrames' | 'items' | 'inPoint' | 'outPoint'>,
  renderWholeProject: boolean,
): ExportRange {
  const { inPoint, outPoint, durationFrames } = seq
  const marked = !renderWholeProject && inPoint !== null && outPoint !== null && outPoint > inPoint
  const start = marked ? Math.min(durationFrames, Math.max(0, inPoint)) : 0
  const end = marked ? Math.min(durationFrames, Math.max(0, outPoint)) : durationFrames
  // A fixed composition can cut a clip short or leave an empty tail. Both require
  // explicit bounds for subtitle trimming and must rule out copying the full source.
  const bounded = marked || seq.items.reduce(
    (last, item) => Math.max(last, item.from + item.durationInFrames), 0,
  ) !== durationFrames
  return {
    start, end, duration: end - start,
    selection: bounded ? { inPoint: start, outPoint: end } : { inPoint: null, outPoint: null },
  }
}
