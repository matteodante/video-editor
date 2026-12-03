import type { TimelineItem } from '@/types/timeline'
import type {
  Transition,
  TransitionBreakage,
  TransitionBreakageReason,
  TransitionRepairResult,
} from '@/types/transition'
import {
  areFramesAligned,
  areFramesOverlapping,
  getMaxTransitionDurationForHandles,
} from './transition-utils'

const VALID_TRANSITION_TYPES = new Set(['video', 'image', 'composition'])

export function repairTransitions(
  changedClipIds: string[],
  currentItems: TimelineItem[],
  currentTransitions: Transition[],
  deletedClipIds: Set<string> = new Set(),
  timelineFps: number = 30,
): TransitionRepairResult {
  const valid: Transition[] = []
  const repaired: TransitionRepairResult['repaired'] = []
  const broken: TransitionBreakage[] = []

  const itemsById = new Map<string, TimelineItem>()
  for (const item of currentItems) {
    itemsById.set(item.id, item)
  }

  const trackItems = new Map<string, TimelineItem[]>()
  for (const item of currentItems) {
    if (!VALID_TRANSITION_TYPES.has(item.type)) continue
    if (!trackItems.has(item.trackId)) trackItems.set(item.trackId, [])
    trackItems.get(item.trackId)!.push(item)
  }
  for (const items of trackItems.values()) {
    items.sort((a, b) => a.from - b.from)
  }

  const changedIds = new Set(changedClipIds)

  for (const transition of currentTransitions) {
    const leftChanged = changedIds.has(transition.leftClipId)
    const rightChanged = changedIds.has(transition.rightClipId)

    if (!leftChanged && !rightChanged) {
      valid.push(transition)
      continue
    }

    const result = tryRepairTransition(
      transition,
      itemsById,
      deletedClipIds,
      trackItems,
      timelineFps,
    )

    if (result.status === 'valid') {
      valid.push(transition)
    } else if (result.status === 'repaired') {
      repaired.push({
        original: transition,
        repaired: result.repaired!,
        action: result.action!,
      })
    } else {
      broken.push(result.breakage!)
    }
  }

  return { valid, repaired, broken }
}

interface RepairAttemptResult {
  status: 'valid' | 'repaired' | 'broken'
  repaired?: Transition
  action?: string
  breakage?: TransitionBreakage
}

function tryRepairTransition(
  transition: Transition,
  itemsById: Map<string, TimelineItem>,
  deletedClipIds: Set<string>,
  trackItems: Map<string, TimelineItem[]>,
  timelineFps: number,
): RepairAttemptResult {
  const leftClip = itemsById.get(transition.leftClipId)
  const rightClip = itemsById.get(transition.rightClipId)

  if (!leftClip || !rightClip) {
    const reassigned = tryReassignClip(
      transition,
      leftClip,
      rightClip,
      itemsById,
      deletedClipIds,
      trackItems,
    )
    if (reassigned) return reassigned

    const deletedIds: string[] = []
    if (!leftClip) deletedIds.push(transition.leftClipId)
    if (!rightClip) deletedIds.push(transition.rightClipId)

    return {
      status: 'broken',
      breakage: createBreakage(
        transition,
        'clip_deleted',
        `Transition removed: clip${deletedIds.length > 1 ? 's' : ''} deleted`,
        deletedIds,
      ),
    }
  }

  if (leftClip.trackId !== rightClip.trackId) {
    return {
      status: 'broken',
      breakage: createBreakage(
        transition,
        'cross_track',
        'Transition removed: clips moved to different tracks',
        [transition.leftClipId, transition.rightClipId],
      ),
    }
  }

  const leftEnd = leftClip.from + leftClip.durationInFrames
  const isAdjacent = areFramesAligned(leftEnd, rightClip.from)
  const isOverlapping = areFramesOverlapping(leftEnd, rightClip.from)
  if (!isAdjacent && !isOverlapping) {
    return {
      status: 'broken',
      breakage: createBreakage(
        transition,
        'not_adjacent',
        'Transition removed: clips no longer meet at the cut',
        [transition.leftClipId, transition.rightClipId],
      ),
    }
  }

  if (!VALID_TRANSITION_TYPES.has(leftClip.type) || !VALID_TRANSITION_TYPES.has(rightClip.type)) {
    return {
      status: 'broken',
      breakage: createBreakage(
        transition,
        'invalid_type',
        'Transition removed: clip type does not support transitions',
        [transition.leftClipId, transition.rightClipId],
      ),
    }
  }

  if (isAdjacent) {
    const maxDuration = getMaxTransitionDurationForHandles(
      leftClip,
      rightClip,
      transition.alignment,
      timelineFps,
    )
    if (maxDuration <= 0) {
      return {
        status: 'broken',
        breakage: createBreakage(
          transition,
          'insufficient_handle',
          'Transition removed: clips do not have enough handle for any duration',
          [transition.leftClipId, transition.rightClipId],
        ),
      }
    }

    if (transition.durationInFrames > maxDuration) {
      return {
        status: 'repaired',
        repaired: { ...transition, durationInFrames: maxDuration },
        action: `Duration adjusted from ${transition.durationInFrames} to ${maxDuration} frames (handle limited)`,
      }
    }

    return { status: 'valid' }
  }

  const actualOverlap = leftEnd - rightClip.from
  if (actualOverlap < transition.durationInFrames) {
    const newDuration = Math.max(2, Math.floor(actualOverlap))
    if (
      newDuration >= 2 &&
      newDuration < leftClip.durationInFrames &&
      newDuration < rightClip.durationInFrames
    ) {
      return {
        status: 'repaired',
        repaired: { ...transition, durationInFrames: newDuration },
        action: `Duration adjusted from ${transition.durationInFrames} to ${newDuration} frames (legacy overlap shrunk)`,
      }
    }

    return {
      status: 'broken',
      breakage: createBreakage(
        transition,
        'invalid_duration',
        'Transition removed: legacy overlap too small for any transition duration',
        [transition.leftClipId, transition.rightClipId],
      ),
    }
  }

  if (
    transition.durationInFrames >= leftClip.durationInFrames ||
    transition.durationInFrames >= rightClip.durationInFrames
  ) {
    const maxDuration = Math.min(leftClip.durationInFrames, rightClip.durationInFrames) - 1
    const newDuration = Math.max(2, maxDuration)
    if (newDuration >= 2) {
      return {
        status: 'repaired',
        repaired: { ...transition, durationInFrames: newDuration },
        action: `Duration adjusted from ${transition.durationInFrames} to ${newDuration} frames (clip too short)`,
      }
    }

    return {
      status: 'broken',
      breakage: createBreakage(
        transition,
        'invalid_duration',
        'Transition removed: clips too short for any transition duration',
        [transition.leftClipId, transition.rightClipId],
      ),
    }
  }

  return { status: 'valid' }
}

function tryReassignClip(
  transition: Transition,
  leftClip: TimelineItem | undefined,
  rightClip: TimelineItem | undefined,
  _itemsById: Map<string, TimelineItem>,
  _deletedClipIds: Set<string>,
  trackItems: Map<string, TimelineItem[]>,
): RepairAttemptResult | null {
  if (!leftClip && !rightClip) return null

  const existingClip = leftClip || rightClip
  if (!existingClip) return null

  const isLeftMissing = !leftClip
  const trackClips = trackItems.get(existingClip.trackId)
  if (!trackClips) return null

  const existingIndex = trackClips.findIndex((c) => c.id === existingClip.id)
  if (existingIndex === -1) return null

  let candidate: TimelineItem | undefined
  if (isLeftMissing) {
    candidate = trackClips[existingIndex - 1]
    if (candidate) {
      const candidateEnd = candidate.from + candidate.durationInFrames
      if (
        !areFramesAligned(candidateEnd, existingClip.from) &&
        !areFramesOverlapping(candidateEnd, existingClip.from)
      ) {
        candidate = undefined
      }
    }
  } else {
    candidate = trackClips[existingIndex + 1]
    if (candidate) {
      const existingEnd = existingClip.from + existingClip.durationInFrames
      if (
        !areFramesAligned(existingEnd, candidate.from) &&
        !areFramesOverlapping(existingEnd, candidate.from)
      ) {
        candidate = undefined
      }
    }
  }

  if (!candidate || !VALID_TRANSITION_TYPES.has(candidate.type)) return null

  const repairedTransition: Transition = {
    ...transition,
    leftClipId: isLeftMissing ? candidate.id : transition.leftClipId,
    rightClipId: isLeftMissing ? transition.rightClipId : candidate.id,
  }

  return {
    status: 'repaired',
    repaired: repairedTransition,
    action: `Clip reassigned: ${isLeftMissing ? 'left' : 'right'} clip replaced with adjacent clip`,
  }
}

function createBreakage(
  transition: Transition,
  reason: TransitionBreakageReason,
  message: string,
  affectedClipIds: string[],
): TransitionBreakage {
  return {
    transitionId: transition.id,
    transition,
    reason,
    message,
    affectedClipIds,
  }
}
