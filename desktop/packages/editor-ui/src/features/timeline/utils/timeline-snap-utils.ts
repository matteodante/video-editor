import type { SnapTarget } from '../types/drag'
import type { TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'

export interface ItemSnapEdge {
  frame: number
  type: 'item-start' | 'item-end'
  itemId?: string
}

export function getFilteredItemSnapEdges(
  items: TimelineItem[],
  transitions: Transition[],
  visibleTrackIds: Set<string>,
  excludeItemIds?: string[],
  options: {
    includeTransitionMidpoints?: boolean
  } = {},
): ItemSnapEdge[] {
  const edges: ItemSnapEdge[] = []
  const excludedIds = excludeItemIds ? new Set(excludeItemIds) : null
  const includeTransitionMidpoints = options.includeTransitionMidpoints ?? true

  const itemById = new Map(items.map((i) => [i.id, i]))

  const suppressEnd = new Set<string>()
  const suppressStart = new Set<string>()

  for (const t of transitions) {
    suppressEnd.add(t.leftClipId)
    suppressStart.add(t.rightClipId)

    const leftClip = itemById.get(t.leftClipId)
    const rightClip = itemById.get(t.rightClipId)
    if (
      includeTransitionMidpoints &&
      leftClip &&
      rightClip &&
      visibleTrackIds.has(leftClip.trackId) &&
      visibleTrackIds.has(rightClip.trackId) &&
      !excludedIds?.has(leftClip.id) &&
      !excludedIds?.has(rightClip.id)
    ) {
      const midpoint = rightClip.from + Math.ceil(t.durationInFrames / 2)
      edges.push({ frame: midpoint, type: 'item-start', itemId: t.rightClipId })
    }
  }

  for (const item of items) {
    if (!visibleTrackIds.has(item.trackId)) continue
    if (excludedIds?.has(item.id)) continue

    if (!suppressStart.has(item.id)) {
      edges.push({ frame: item.from, type: 'item-start', itemId: item.id })
    }
    if (!suppressEnd.has(item.id)) {
      edges.push({ frame: item.from + item.durationInFrames, type: 'item-end', itemId: item.id })
    }
  }

  return edges
}

export function generateGridSnapPoints(
  durationInSeconds: number,
  fps: number,
  zoomLevel: number,
): number[] {
  const snapPoints: number[] = []

  let intervalSeconds: number
  if (zoomLevel > 2) {
    intervalSeconds = 1
  } else if (zoomLevel > 0.5) {
    intervalSeconds = 5
  } else {
    intervalSeconds = 10
  }

  for (let time = 0; time <= durationInSeconds; time += intervalSeconds) {
    snapPoints.push(Math.round(time * fps))
  }

  return snapPoints
}

const sortedSnapTargetsCache = new WeakMap<readonly SnapTarget[], readonly SnapTarget[]>()

function getSortedSnapTargets(snapTargets: SnapTarget[]): readonly SnapTarget[] {
  let sorted = sortedSnapTargetsCache.get(snapTargets)
  if (!sorted) {
    sorted = [...snapTargets].sort((a, b) => a.frame - b.frame)
    sortedSnapTargetsCache.set(snapTargets, sorted)
  }
  return sorted
}

function lowerBoundSnapIndex(sorted: readonly SnapTarget[], targetFrame: number): number {
  let low = 0
  let high = sorted.length - 1
  let position = -1
  while (low <= high) {
    const middle = (low + high) >>> 1
    if (sorted[middle]!.frame <= targetFrame) {
      position = middle
      low = middle + 1
    } else {
      high = middle - 1
    }
  }
  return position
}

function snapDistance(snapTarget: SnapTarget, targetFrame: number): number {
  return Math.abs(snapTarget.frame - targetFrame)
}

export function findNearestSnapTarget(
  targetFrame: number,
  snapTargets: SnapTarget[],
  thresholdFrames: number,
): SnapTarget | null {
  if (snapTargets.length === 0) {
    return null
  }

  const sorted = getSortedSnapTargets(snapTargets)
  const position = lowerBoundSnapIndex(sorted, targetFrame)

  let nearestTarget: SnapTarget | null = null
  let minDistance = thresholdFrames

  const left = position >= 0 ? sorted[position]! : null
  const right = position + 1 < sorted.length ? sorted[position + 1]! : null

  if (left) {
    const distance = snapDistance(left, targetFrame)
    if (distance < minDistance) {
      nearestTarget = left
      minDistance = distance
    }
  }
  if (right) {
    const distance = snapDistance(right, targetFrame)
    if (distance < minDistance) {
      nearestTarget = right
    }
  }

  return nearestTarget
}

export function findNearestSnapTargetExcluding(
  targetFrame: number,
  snapTargets: SnapTarget[],
  thresholdFrames: number,
  excludeItemIds?: Set<string>,
): SnapTarget | null {
  if (snapTargets.length === 0) {
    return null
  }

  const sorted = getSortedSnapTargets(snapTargets)
  const isExcluded = (target: SnapTarget): boolean =>
    excludeItemIds ? target.itemId !== undefined && excludeItemIds.has(target.itemId) : false

  const position = lowerBoundSnapIndex(sorted, targetFrame)

  let nearestTarget: SnapTarget | null = null
  let minDistance = thresholdFrames

  let left = position
  let right = position + 1
  while (left >= 0 || right < sorted.length) {
    if (left >= 0) {
      const candidate = sorted[left]!
      const distance = snapDistance(candidate, targetFrame)
      if (distance >= minDistance && distance > 0) {
        left = -1
      } else {
        if (!isExcluded(candidate) && distance < minDistance) {
          nearestTarget = candidate
          minDistance = distance
        }
        left--
      }
    }
    if (right < sorted.length) {
      const candidate = sorted[right]!
      const distance = snapDistance(candidate, targetFrame)
      if (distance >= minDistance && distance > 0) {
        right = sorted.length
      } else {
        if (!isExcluded(candidate) && distance < minDistance) {
          nearestTarget = candidate
          minDistance = distance
        }
        right++
      }
    }
  }

  return nearestTarget
}

export function calculateAdaptiveSnapThreshold(
  zoomLevel: number,
  baseThresholdPixels: number,
  pixelsPerSecond: number,
  fps: number,
): number {
  const thresholdPixels = baseThresholdPixels / Math.sqrt(zoomLevel)

  const secondsPerPixel = 1 / pixelsPerSecond
  const thresholdSeconds = thresholdPixels * secondsPerPixel
  const thresholdFrames = Math.ceil(thresholdSeconds * fps)

  return Math.max(1, thresholdFrames)
}
