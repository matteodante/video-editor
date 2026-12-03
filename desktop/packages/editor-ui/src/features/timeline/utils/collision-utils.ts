import type { TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { createLogger } from '@/shared/logging/logger'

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
