import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { createLogger } from '@/shared/logging/logger'
import { isTrackCompatibleWithItemType } from './track-item-compatibility'

const logger = createLogger('CollisionUtils')

export interface CollisionRect {
  trackId: string
  from: number
  durationInFrames: number
}

const EMPTY_TRACK_ITEMS: CollisionRect[] = []

function compareCollisionRectsByFrom(a: CollisionRect, b: CollisionRect): number {
  return a.from - b.from
}

function rangesOverlap(start1: number, end1: number, start2: number, end2: number): boolean {
  return start1 < end2 && start2 < end1
}

function hasAvailableSpace(
  position: number,
  durationInFrames: number,
  trackItems: ReadonlyArray<CollisionRect>,
): boolean {
  const testEnd = position + durationInFrames
  return !trackItems.some((item) => {
    const itemEnd = item.from + item.durationInFrames
    return rangesOverlap(position, testEnd, item.from, itemEnd)
  })
}

function findSpaceBackward(
  proposedFrom: number,
  durationInFrames: number,
  trackItems: ReadonlyArray<CollisionRect>,
): number | null {
  const proposedEnd = proposedFrom + durationInFrames
  const collision = trackItems.find((item) => {
    const itemEnd = item.from + item.durationInFrames
    return rangesOverlap(proposedFrom, proposedEnd, item.from, itemEnd)
  })

  if (!collision) {
    return proposedFrom
  }

  const snapBackPosition = collision.from - durationInFrames

  if (snapBackPosition < 0) {
    return null
  }

  if (hasAvailableSpace(snapBackPosition, durationInFrames, trackItems)) {
    return snapBackPosition
  }

  return null
}

function findSpaceForward(
  proposedFrom: number,
  durationInFrames: number,
  trackItems: ReadonlyArray<CollisionRect>,
): number | null {
  let testPosition = proposedFrom
  const MAX_ITERATIONS = 1000
  let iterations = 0

  while (iterations < MAX_ITERATIONS) {
    iterations++

    const collision = trackItems.find((item) => {
      const itemEnd = item.from + item.durationInFrames
      const testEnd = testPosition + durationInFrames
      return rangesOverlap(testPosition, testEnd, item.from, itemEnd)
    })

    if (!collision) {
      return testPosition
    }

    testPosition = collision.from + collision.durationInFrames
  }

  logger.error('findSpaceForward: too many iterations, aborting')
  return null
}

export function buildCollisionTrackItemsMap(
  allItems: ReadonlyArray<CollisionRect | TimelineItem>,
): Map<string, CollisionRect[]> {
  const trackItemsById = new Map<string, CollisionRect[]>()

  allItems.forEach((item) => {
    const existingTrackItems = trackItemsById.get(item.trackId)
    if (existingTrackItems) {
      existingTrackItems.push(item)
    } else {
      trackItemsById.set(item.trackId, [item])
    }
  })

  trackItemsById.forEach((trackItems) => {
    trackItems.sort(compareCollisionRectsByFrom)
  })

  return trackItemsById
}

export function findNearestAvailableSpaceInTrackItems(
  proposedFrom: number,
  durationInFrames: number,
  trackItems: ReadonlyArray<CollisionRect>,
): number | null {
  if (hasAvailableSpace(proposedFrom, durationInFrames, trackItems)) {
    return proposedFrom
  }

  const proposedEnd = proposedFrom + durationInFrames
  const collision = trackItems.find((item) => {
    const itemEnd = item.from + item.durationInFrames
    return rangesOverlap(proposedFrom, proposedEnd, item.from, itemEnd)
  })

  if (!collision) {
    return proposedFrom
  }

  const collisionEnd = collision.from + collision.durationInFrames
  const distanceToBackEdge = proposedFrom - (collision.from - durationInFrames)
  const distanceToFrontEdge = collisionEnd - proposedFrom

  if (distanceToBackEdge <= distanceToFrontEdge) {
    const backwardPosition = findSpaceBackward(proposedFrom, durationInFrames, trackItems)
    if (backwardPosition !== null) {
      return backwardPosition
    }
    return findSpaceForward(proposedFrom, durationInFrames, trackItems)
  }

  const forwardPosition = findSpaceForward(proposedFrom, durationInFrames, trackItems)
  if (forwardPosition !== null) {
    return forwardPosition
  }
  return findSpaceBackward(proposedFrom, durationInFrames, trackItems)
}

export function findNearestAvailableSpace(
  proposedFrom: number,
  durationInFrames: number,
  trackId: string,
  allItems: ReadonlyArray<CollisionRect | TimelineItem>,
): number | null {
  const trackItems = buildCollisionTrackItemsMap(allItems).get(trackId) ?? EMPTY_TRACK_ITEMS
  return findNearestAvailableSpaceInTrackItems(proposedFrom, durationInFrames, trackItems)
}

export interface RigidGroupItem {
  id: string
  proposedFrom: number
  durationInFrames: number
  trackId: string
}

interface ShiftForbiddenInterval {
  start: number
  end: number
}

/**
 * Find the smallest-magnitude rigid frame shift `delta` applied uniformly to every item
 * in `groupItems` such that:
 * 1. Every item has `proposedFrom + delta >= 0`.
 * 2. No item overlaps any obstacle on its `trackId`.
 */
export function findNearestAvailableGroupShift(
  groupItems: ReadonlyArray<RigidGroupItem>,
  obstacles: ReadonlyArray<CollisionRect | TimelineItem>,
  options?: { preferForwardOnly?: boolean },
): number | null {
  if (groupItems.length === 0) {
    return 0
  }

  let minProposedFrom = Infinity
  for (const item of groupItems) {
    if (item.proposedFrom < minProposedFrom) {
      minProposedFrom = item.proposedFrom
    }
  }
  const minAllowedShift = -minProposedFrom

  const obstaclesByTrack = buildCollisionTrackItemsMap(obstacles)
  const forbiddenIntervals: ShiftForbiddenInterval[] = []

  for (const item of groupItems) {
    if (item.durationInFrames <= 0) continue
    const trackObstacles = obstaclesByTrack.get(item.trackId)
    if (!trackObstacles || trackObstacles.length === 0) continue

    const itemEnd = item.proposedFrom + item.durationInFrames
    for (const obstacle of trackObstacles) {
      if (obstacle.durationInFrames <= 0) continue
      const obstacleEnd = obstacle.from + obstacle.durationInFrames
      const start = obstacle.from - itemEnd
      const end = obstacleEnd - item.proposedFrom
      if (start < end) {
        forbiddenIntervals.push({ start, end })
      }
    }
  }

  forbiddenIntervals.sort((left, right) => left.start - right.start || left.end - right.end)

  const mergedForbidden: ShiftForbiddenInterval[] = []
  for (const interval of forbiddenIntervals) {
    const previous = mergedForbidden[mergedForbidden.length - 1]
    if (!previous || interval.start >= previous.end) {
      mergedForbidden.push({ start: interval.start, end: interval.end })
    } else if (interval.end > previous.end) {
      previous.end = interval.end
    }
  }

  let forwardShift = Math.max(0, minAllowedShift)
  for (const interval of mergedForbidden) {
    if (interval.end <= forwardShift) continue
    if (interval.start >= forwardShift) break
    forwardShift = interval.end
  }

  let backwardShift: number | null = null
  if (!options?.preferForwardOnly && minAllowedShift <= 0) {
    let candidate = 0
    for (let index = mergedForbidden.length - 1; index >= 0; index -= 1) {
      const interval = mergedForbidden[index]!
      if (interval.start >= candidate) continue
      if (interval.end <= candidate) break
      candidate = interval.start
    }
    if (candidate >= minAllowedShift) {
      backwardShift = candidate
    }
  }

  if (backwardShift !== null && Math.abs(backwardShift) <= Math.abs(forwardShift)) {
    return backwardShift
  }

  return forwardShift
}

export function resolveMultiItemVerticalTrackAssignments(options: {
  draggedItems: ReadonlyArray<{ id: string; initialTrackId: string }>
  itemTypeById: ReadonlyMap<string, TimelineItem['type']>
  tracks: ReadonlyArray<TimelineTrack>
  itemsExcludingDragged: ReadonlyArray<TimelineItem>
  startTrackId: string
  targetAnchorTrackId: string
  explicitTrackAssignments?: ReadonlyMap<string, string> | null
}): Map<string, string> {
  const {
    draggedItems,
    itemTypeById,
    tracks,
    itemsExcludingDragged,
    startTrackId,
    targetAnchorTrackId,
    explicitTrackAssignments,
  } = options

  const assignments = new Map<string, string>()
  const trackIndexById = new Map(tracks.map((track, index) => [track.id, index]))

  const remainingByKind: Record<'video' | 'audio', Array<{ id: string; initialTrackId: string }>> = {
    video: [],
    audio: [],
  }

  for (const draggedItem of draggedItems) {
    const explicit = explicitTrackAssignments?.get(draggedItem.id)
    if (explicit) {
      assignments.set(draggedItem.id, explicit)
      continue
    }

    const itemType = itemTypeById.get(draggedItem.id)
    const kind: 'video' | 'audio' = itemType === 'audio' ? 'audio' : 'video'
    remainingByKind[kind].push(draggedItem)
  }

  const anchorTrackIndex = trackIndexById.get(startTrackId) ?? -1
  const targetAnchorIndex = trackIndexById.get(targetAnchorTrackId) ?? -1
  const rawTrackDelta =
    anchorTrackIndex !== -1 && targetAnchorIndex !== -1 ? targetAnchorIndex - anchorTrackIndex : 0

  const anchorItemType = draggedItems
    .map((entry) => itemTypeById.get(entry.id))
    .find((type, index) => draggedItems[index]?.initialTrackId === startTrackId && type !== undefined)
  const anchorKind: 'video' | 'audio' = anchorItemType === 'audio' ? 'audio' : 'video'

  const canShiftKindByDelta = (
    kindItems: ReadonlyArray<{ id: string; initialTrackId: string }>,
    delta: number,
  ): boolean => {
    for (const entry of kindItems) {
      const initialIndex = trackIndexById.get(entry.initialTrackId)
      if (initialIndex === undefined) return false
      const targetIndex = initialIndex + delta
      if (targetIndex < 0 || targetIndex >= tracks.length) return false
      const targetTrack = tracks[targetIndex]
      const itemType = itemTypeById.get(entry.id)
      if (
        !targetTrack ||
        targetTrack.isGroup ||
        targetTrack.locked ||
        !itemType ||
        !isTrackCompatibleWithItemType(targetTrack, itemsExcludingDragged, itemType)
      ) {
        return false
      }
    }
    return true
  }

  const findClampedDeltaForKind = (
    kindItems: ReadonlyArray<{ id: string; initialTrackId: string }>,
    desiredDelta: number,
  ): number => {
    if (desiredDelta === 0 || kindItems.length === 0) return 0
    const step = desiredDelta > 0 ? -1 : 1
    for (let delta = desiredDelta; delta !== 0; delta += step) {
      if (canShiftKindByDelta(kindItems, delta)) {
        return delta
      }
    }
    return 0
  }

  const anchorKindDelta = findClampedDeltaForKind(remainingByKind[anchorKind], rawTrackDelta)
  const otherKind: 'video' | 'audio' = anchorKind === 'video' ? 'audio' : 'video'
  const otherKindDelta =
    anchorKindDelta !== 0 && canShiftKindByDelta(remainingByKind[otherKind], anchorKindDelta)
      ? anchorKindDelta
      : 0

  const applyDelta = (
    kindItems: ReadonlyArray<{ id: string; initialTrackId: string }>,
    delta: number,
  ) => {
    for (const entry of kindItems) {
      const initialIndex = trackIndexById.get(entry.initialTrackId)
      const targetTrack =
        delta !== 0 && initialIndex !== undefined ? tracks[initialIndex + delta] : undefined
      assignments.set(entry.id, targetTrack?.id ?? entry.initialTrackId)
    }
  }

  applyDelta(remainingByKind[anchorKind], anchorKindDelta)
  applyDelta(remainingByKind[otherKind], otherKindDelta)

  return assignments
}

export interface OverlapInfo {
  itemA: string
  itemB: string
  trackId: string
  overlapFrames: number
}

export function detectOverlappingItems(
  items: ReadonlyArray<TimelineItem>,
  transitions: ReadonlyArray<Transition>,
): OverlapInfo[] {
  const transitionPairs = new Set<string>()
  for (const t of transitions) {
    transitionPairs.add(`${t.leftClipId}:${t.rightClipId}`)
    transitionPairs.add(`${t.rightClipId}:${t.leftClipId}`)
  }

  const byTrack = new Map<string, TimelineItem[]>()
  for (const item of items) {
    let group = byTrack.get(item.trackId)
    if (!group) {
      group = []
      byTrack.set(item.trackId, group)
    }
    group.push(item)
  }

  const overlaps: OverlapInfo[] = []

  for (const [trackId, trackItems] of byTrack) {
    const sorted = [...trackItems].sort((a, b) => a.from - b.from)

    for (let i = 0; i < sorted.length; i++) {
      const current = sorted[i]!
      const currentEnd = current.from + current.durationInFrames

      for (let j = i + 1; j < sorted.length; j++) {
        const next = sorted[j]!
        if (next.from >= currentEnd) break

        if (transitionPairs.has(`${current.id}:${next.id}`)) continue

        overlaps.push({
          itemA: current.id,
          itemB: next.id,
          trackId,
          overlapFrames: currentEnd - next.from,
        })
      }
    }
  }

  return overlaps
}
