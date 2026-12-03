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

  const leftSourceEnd =
    leftItem.sourceEnd ??
    (leftItem.sourceStart ?? 0) + leftItem.durationInFrames * (leftItem.speed || 1)
  const rightSourceStart = rightItem.sourceStart ?? 0
  if (Math.abs(leftSourceEnd - rightSourceStart) > 0.5) return false

  return true
}

export function canJoinMultipleItems(items: TimelineItem[]): boolean {
  if (items.length < 2) return false

  const sorted = [...items].sort((a, b) => a.from - b.from)

  for (let i = 0; i < sorted.length - 1; i++) {
    if (!canJoinItems(sorted[i]!, sorted[i + 1]!)) {
      return false
    }
  }

  return true
}
