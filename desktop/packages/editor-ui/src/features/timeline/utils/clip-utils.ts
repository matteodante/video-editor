import type { TimelineItem } from '@/types/timeline'
import { areFramesAligned } from './frame-alignment'

export function canJoinItems(leftItem: TimelineItem, rightItem: TimelineItem): boolean {
  if (leftItem.originId !== rightItem.originId) return false
  if (leftItem.trackId !== rightItem.trackId) return false
  const leftSourceKey = leftItem.compositionId ?? leftItem.mediaId
  const rightSourceKey = rightItem.compositionId ?? rightItem.mediaId
  if (!leftSourceKey || leftSourceKey !== rightSourceKey) return false
  if (!areFramesAligned(leftItem.from + leftItem.durationInFrames, rightItem.from)) return false
  if ((leftItem.speed || 1) !== (rightItem.speed || 1)) return false
  if (Boolean(leftItem.isReversed) !== Boolean(rightItem.isReversed)) return false

  const leftSourceEnd =
    leftItem.sourceEnd ??
    (leftItem.sourceStart ?? 0) + leftItem.durationInFrames * (leftItem.speed || 1)
  const rightSourceStart = rightItem.sourceStart ?? 0
  if (Math.abs(leftSourceEnd - rightSourceStart) > 0.5) return false

  return true
}

/** A linked A/V selection contains one complete sequence per track. */
export function groupJoinSelection(items: TimelineItem[], lockedTrackIds: readonly string[] = []): TimelineItem[][] {
  const tracks = new Map<string, TimelineItem[]>()
  for (const item of items) {
    const group = tracks.get(item.trackId)
    if (group) group.push(item)
    else tracks.set(item.trackId, [item])
  }
  const groups = Array.from(tracks.values(), (group) => group.sort((a, b) => a.from - b.from))
  const primary = groups[0]
  if (!primary || primary.length < 2) return []
  for (const group of groups) {
    if (group.length !== primary.length || group.some((item) => item.type !== group[0]!.type)) {
      return []
    }
    if (group === primary) continue
    for (const [index, item] of group.entries()) {
      const partner = primary[index]!
      if (
        !item.linkedGroupId ||
        item.linkedGroupId !== partner.linkedGroupId ||
        item.from !== partner.from ||
        item.durationInFrames !== partner.durationInFrames
      ) return []
    }
  }
  // Keep the valid A/V sequence even if its synchronized partner is a different take.
  return groups.filter((group) =>
    !lockedTrackIds.includes(group[0]!.trackId) &&
    group.every((item, index) => index === 0 || canJoinItems(group[index - 1]!, item)),
  )
}

export function canJoinMultipleItems(items: TimelineItem[], lockedTrackIds?: readonly string[]): boolean {
  return groupJoinSelection(items, lockedTrackIds).length > 0
}
