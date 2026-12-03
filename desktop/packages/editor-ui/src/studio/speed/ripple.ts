import type { TimelineItem } from '@/types/timeline'

export function overlapPushAfterStretch(
  items: readonly TimelineItem[],
  stretchedIds: ReadonlySet<string>,
  oldEnd: number,
): number {
  let push = 0
  for (const stretched of items) {
    if (!stretchedIds.has(stretched.id)) continue
    let nextStart = Number.POSITIVE_INFINITY
    for (const other of items) {
      if (other.trackId !== stretched.trackId || stretchedIds.has(other.id)) continue
      if (other.from >= oldEnd && other.from < nextStart) nextStart = other.from
    }
    if (nextStart === Number.POSITIVE_INFINITY) continue
    push = Math.max(push, stretched.from + stretched.durationInFrames - nextStart)
  }
  return push
}
