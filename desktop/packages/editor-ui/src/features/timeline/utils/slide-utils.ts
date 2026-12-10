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

/**
 * Source frames a linked counterpart of a slid clip slips by: the slid clip's own continuity
 * slip, in the counterpart's source frames. The session slips every slid clip alike, whatever
 * the counterpart's own neighbours are, so the picture and its sound stay in sync.
 */
export function computeSlideCounterpartSourceDelta(
  slidItem: TimelineItem,
  counterpart: TimelineItem,
  slidItemSourceDelta: number,
  timelineFps: number,
): number {
  if (slidItemSourceDelta === 0) return 0
  const ratio = (counterpart.sourceFps ?? timelineFps) / (slidItem.sourceFps ?? timelineFps)
  return slidItemSourceDelta * ratio
}
