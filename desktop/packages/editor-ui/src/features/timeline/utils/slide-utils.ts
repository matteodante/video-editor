import type { TimelineItem } from '@/types/timeline'
import { canJoinItems } from './clip-utils'
import { isMediaItem, timelineToSourceFrames } from './source-calculations'
import { computeClampedSlipDelta } from './slip-utils'

export function computeSlideContinuitySourceDelta(
  slidItem: TimelineItem,
  leftNeighbor: TimelineItem | null,
  rightNeighbor: TimelineItem | null,
  slideDelta: number,
  timelineFps: number,
): number {
  if (slideDelta === 0) return 0
  if (!leftNeighbor || !rightNeighbor) return 0
  if (!canJoinItems(leftNeighbor, slidItem) || !canJoinItems(slidItem, rightNeighbor)) return 0
  if (!isMediaItem(slidItem)) return 0
  if (slidItem.sourceEnd === undefined) return 0

  const speed = slidItem.speed ?? 1
  const sourceFps = slidItem.sourceFps ?? timelineFps
  const sourceStart = slidItem.sourceStart ?? 0
  const sourceEnd = slidItem.sourceEnd
  const sourceDelta = timelineToSourceFrames(slideDelta, speed, timelineFps, sourceFps)
  const clamped = computeClampedSlipDelta(
    sourceStart,
    sourceEnd,
    slidItem.sourceDuration,
    sourceDelta,
  )

  return clamped
}
