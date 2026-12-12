import { create } from 'zustand'
import { createLogger } from '@/shared/logging/logger'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { TransformProperties } from '@/types/transform'
import type { VisualEffect, ItemEffect } from '@/types/effects'
import {
  joinClipTiming,
  retimedClip,
  splitClipTiming,
  splitReversedVideoTiming,
  type RateStretchOptions,
} from '@/studio/speed'
import { toRate } from '@/studio/time'
export type { RateStretchOptions } from '@/studio/speed'
import {
  clampTrimAmount,
  clampToAdjacentItems,
  calculateTrimSourceUpdate,
} from '../utils/trim-utils'
import {
  getSourceProperties,
  isMediaItem,
  calculateSplitSourceBoundaries,
  timelineToSourceFrames,
  calculateSpeed,
  clampSpeed,
} from '../utils/source-calculations'
import { isCompositionWrapperItem, wouldCreateCompositionCycle } from '../utils/composition-graph'
import { normalizeClassicTrackNames } from '../utils/classic-tracks'
import { pruneEmptyLayerGroups } from '../utils/group-utils'
import { resolveTrackHeight } from '../utils/track-heights'
import { getActiveCompositionId } from './composition-navigation-active'
import { useCompositionsStore } from './compositions-store'
import { useKeyframesStore } from './keyframes-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useMarkersStore } from './markers-store'
import { getEffectiveTimelineMaxFrame, sanitizeInOutPoints } from '../utils/in-out-points'
import {
  normalizeFrameFields,
  normalizeItemUpdates,
  normalizeTrack,
  roundDuration,
  roundFrame,
  trimSubtitleCuesAtEnd,
  trimSubtitleCuesAtStart,
} from './items-store-normalize'
import {
  buildItemsMediaDependencyIds,
  buildMediaDependencyKey,
  buildRippleShiftByItemId,
  getTransitionLinkedIds,
  withItemIndexes,
} from './items-store-indexes'
import type { ItemsIndexState } from './items-store-indexes'

function getLog() {
  return createLogger('ItemsStore')
}

interface ItemsState {
  items: TimelineItem[]
  itemsByTrackId: Record<string, TimelineItem[]>
  itemById: Record<string, TimelineItem>
  itemsByLinkedGroupId: Record<string, TimelineItem[]>
  linkedItemsByItemId: Record<string, TimelineItem[]>
  captionIdsByClipId: Record<string, string[]>
  maxItemEndFrame: number
  mediaDependencyIds: string[]
  mediaDependencyVersion: number
  tracks: TimelineTrack[]
}

interface ItemsActions {
  setItems: (items: TimelineItem[]) => void
  setTracks: (tracks: TimelineTrack[]) => void

  _addItem: (item: TimelineItem) => void
  _addItems: (items: TimelineItem[]) => void
  _updateItem: (id: string, updates: Partial<TimelineItem>) => void
  _removeItems: (ids: string[]) => void

  _rippleDeleteItems: (ids: string[]) => void
  _closeGapAtPosition: (trackId: string, frame: number) => void
  _moveItem: (id: string, newFrom: number, newTrackId?: string) => void
  _moveItems: (updates: Array<{ id: string; from: number; trackId?: string }>) => void
  _duplicateItems: (
    itemIds: string[],
    positions: Array<{ from: number; trackId: string }>,
  ) => TimelineItem[]
  _trimItemStart: (
    id: string,
    trimAmount: number,
    options?: { skipAdjacentClamp?: boolean },
  ) => void
  _trimItemEnd: (id: string, trimAmount: number, options?: { skipAdjacentClamp?: boolean }) => void
  _splitItem: (
    id: string,
    splitFrame: number,
  ) => { leftItem: TimelineItem; rightItem: TimelineItem } | null
  _joinItems: (itemIds: string[]) => void
  _rateStretchItem: (
    id: string,
    newFrom: number,
    newDuration: number,
    newSpeed: number,
    options?: RateStretchOptions,
  ) => void

  _updateItemTransform: (id: string, transform: Partial<TransformProperties>) => void
  _resetItemTransform: (id: string) => void
  _updateItemsTransform: (ids: string[], transform: Partial<TransformProperties>) => void
  _updateItemsTransformMap: (
    transformsMap: Map<string, Partial<TransformProperties>>,
    itemUpdates?: ReadonlyMap<string, Partial<TimelineItem>>,
  ) => void

  _addEffect: (itemId: string, effect: VisualEffect) => void
  _addEffects: (updates: Array<{ itemId: string; effects: VisualEffect[] }>) => void
  _updateEffect: (
    itemId: string,
    effectId: string,
    updates: Partial<{ effect: VisualEffect; enabled: boolean }>,
  ) => void
  _removeEffect: (itemId: string, effectId: string) => void
  _toggleEffect: (itemId: string, effectId: string) => void
  _setItemEffects: (updates: Array<{ itemId: string; effects: ItemEffect[] }>) => void
}

function updateVisualItemEffects(
  state: ItemsState,
  itemId: string,
  updateEffects: (effects: ItemEffect[]) => ItemEffect[],
): ItemsIndexState {
  const nextItems = state.items.map((item) => {
    if (item.id !== itemId) return item
    if (item.type === 'audio') return item

    return {
      ...item,
      effects: updateEffects(item.effects || []),
    } as typeof item
  })
  return withItemIndexes(nextItems, state)
}

function isRateStretchKind(item: TimelineItem): boolean {
  if (item.type === 'video' || item.type === 'audio' || item.type === 'composition') return true
  return item.type === 'image' && item.label?.toLowerCase().endsWith('.gif') === true
}

function hasExplicitSourceBounds(item: TimelineItem): boolean {
  return item.type !== 'image' && item.sourceEnd !== undefined
}

function rateStretchedSpeed(
  item: TimelineItem,
  finalDuration: number,
  newSpeed: number,
  timelineFps: number,
): number {
  if (!hasExplicitSourceBounds(item)) return newSpeed
  const sourceStart = item.sourceStart ?? 0
  const fixedSourceSpan = Math.max(1, (item.sourceEnd ?? sourceStart) - sourceStart)
  const sourceFps = item.sourceFps ?? timelineFps
  return clampSpeed(calculateSpeed(fixedSourceSpan, finalDuration, sourceFps, timelineFps))
}

function rateStretchedItem(
  item: TimelineItem,
  newFrom: number,
  finalDuration: number,
  newSpeed: number,
  timelineFps: number,
): TimelineItem {
  const finalSpeed = rateStretchedSpeed(item, finalDuration, newSpeed, timelineFps)
  const updatedItem = {
    ...item,
    from: roundFrame(newFrom),
    durationInFrames: finalDuration,
    speed: finalSpeed,
  } as typeof item
  if (hasExplicitSourceBounds(item)) return updatedItem

  const sourceStart = item.sourceStart ?? 0
  const sourceFps = item.sourceFps ?? timelineFps
  const sourceFramesNeeded = timelineToSourceFrames(
    finalDuration,
    finalSpeed,
    timelineFps,
    sourceFps,
  )
  const newSourceEnd = sourceStart + sourceFramesNeeded
  const clampedSourceEnd = item.sourceDuration
    ? Math.min(newSourceEnd, item.sourceDuration)
    : newSourceEnd
  updatedItem.sourceEnd = roundFrame(clampedSourceEnd)
  return updatedItem
}

export const useItemsStore = create<ItemsState & ItemsActions>()((set, get) => ({
  items: [],
  itemsByTrackId: {},
  itemById: {},
  itemsByLinkedGroupId: {},
  linkedItemsByItemId: {},
  captionIdsByClipId: {},
  maxItemEndFrame: 0,
  mediaDependencyIds: [],
  mediaDependencyVersion: 0,
  tracks: [],

  setItems: (items) =>
    set((state) => {
      const normalizedItems = items.map((item) => normalizeFrameFields(item))
      return withItemIndexes(normalizedItems, state)
    }),
  setTracks: (tracks) =>
    set((state) => {
      const previousById = new Map(state.tracks.map((track) => [track.id, track]))
      const sortedTracks = pruneEmptyLayerGroups(tracks)
        .map((track) => {
          const previous = previousById.get(track.id)
          const normalized = previous === track ? previous : normalizeTrack(track)
          const height = resolveTrackHeight(normalized.id)
          return normalized.height === height ? normalized : { ...normalized, height }
        })
        .sort((a, b) => (a.order ?? 0) - (b.order ?? 0))
      const nextTracks = normalizeClassicTrackNames(sortedTracks)

      const unchanged =
        nextTracks.length === state.tracks.length &&
        nextTracks.every((track, index) => track === state.tracks[index])

      return { tracks: unchanged ? state.tracks : nextTracks }
    }),

  _addItem: (item) =>
    set((state) => {
      const nextItems = [...state.items, normalizeFrameFields(item)]
      return withItemIndexes(nextItems, state)
    }),

  _addItems: (items) =>
    set((state) => {
      const nextItems = [...state.items, ...items.map((item) => normalizeFrameFields(item))]
      return withItemIndexes(nextItems, state)
    }),

  _updateItem: (id, updates) =>
    set((state) => {
      const nextItems = state.items.map((i) =>
        i.id === id
          ? normalizeFrameFields({ ...i, ...normalizeItemUpdates(updates, i.type === 'audio') } as typeof i)
          : i,
      )
      return withItemIndexes(nextItems, state)
    }),

  _removeItems: (ids) =>
    set((state) => {
      const idsSet = new Set(ids)
      const nextItems = state.items.filter((i) => !idsSet.has(i.id))
      return withItemIndexes(nextItems, state)
    }),

  _rippleDeleteItems: (ids) =>
    set((state) => {
      const idsToDelete = new Set(ids)
      const itemsToDelete = state.items.filter((i) => idsToDelete.has(i.id))

      if (itemsToDelete.length === 0) return state

      const remainingItems = state.items.filter((i) => !idsToDelete.has(i.id))
      const shiftByItemId = buildRippleShiftByItemId(
        remainingItems,
        itemsToDelete,
        state.linkedItemsByItemId,
      )

      const newItems = remainingItems.map((item) => {
        const shiftAmount = shiftByItemId.get(item.id) ?? 0
        return shiftAmount > 0
          ? normalizeFrameFields({ ...item, from: item.from - shiftAmount })
          : item
      })

      return withItemIndexes(newItems, state)
    }),

  _closeGapAtPosition: (trackId, frame) =>
    set((state) => {
      const targetFrame = roundFrame(frame)
      const trackItems = state.items
        .filter((i) => i.trackId === trackId)
        .sort((a, b) => a.from - b.from)

      if (trackItems.length === 0) return state

      let gapStart = 0
      let gapEnd = 0

      for (const item of trackItems) {
        if (targetFrame >= gapStart && targetFrame < item.from) {
          gapEnd = item.from
          break
        }
        gapStart = item.from + item.durationInFrames
      }

      if (gapEnd <= gapStart) return state

      const gapSize = gapEnd - gapStart
      const newItems = state.items.map((item) => {
        if (item.trackId === trackId && item.from >= gapEnd) {
          return normalizeFrameFields({ ...item, from: item.from - gapSize })
        }
        return item
      })

      return withItemIndexes(newItems, state)
    }),

  _moveItem: (id, newFrom, newTrackId) => {
    const normalizedFrom = roundFrame(newFrom)
    return set((state) => {
      const nextItems = state.items.map((item) =>
        item.id === id
          ? normalizeFrameFields({
              ...item,
              from: normalizedFrom,
              ...(newTrackId && { trackId: newTrackId }),
            })
          : item,
      )
      return withItemIndexes(nextItems, state)
    })
  },

  _moveItems: (updates) =>
    set((state) => {
      const updateMap = new Map(updates.map((u) => [u.id, { ...u, from: roundFrame(u.from) }]))
      const nextItems = state.items.map((item) => {
        const update = updateMap.get(item.id)
        if (!update) return item
        return normalizeFrameFields({
          ...item,
          from: update.from,
          ...(update.trackId && { trackId: update.trackId }),
        })
      })
      return withItemIndexes(nextItems, state)
    }),

  _duplicateItems: (itemIds, positions) => {
    const state = get()
    const itemsMap = new Map(state.items.map((i) => [i.id, i]))
    const newItems: TimelineItem[] = []
    const activeCompositionId = getActiveCompositionId()
    const compositionById = useCompositionsStore.getState().compositionById
    const linkedGroupMap = new Map<string, string>()
    const duplicatedItemIdByOriginalId = new Map<string, string>()

    for (let i = 0; i < itemIds.length; i++) {
      const original = itemsMap.get(itemIds[i]!)
      const position = positions[i]!
      if (!original || !position) continue
      if (
        activeCompositionId !== null &&
        isCompositionWrapperItem(original) &&
        wouldCreateCompositionCycle({
          parentCompositionId: activeCompositionId,
          insertedCompositionId: original.compositionId,
          compositionById,
        })
      ) {
        continue
      }

      const duplicate = {
        ...original,
        id: crypto.randomUUID(),
        from: roundFrame(position.from),
        trackId: position.trackId,
        originId: crypto.randomUUID(),
        linkedGroupId: original.linkedGroupId
          ? (linkedGroupMap.get(original.linkedGroupId) ??
            linkedGroupMap
              .set(original.linkedGroupId, crypto.randomUUID())
              .get(original.linkedGroupId))
          : undefined,
      } as TimelineItem

      newItems.push(normalizeFrameFields(duplicate))
      duplicatedItemIdByOriginalId.set(original.id, duplicate.id)
    }

    const remappedItems = newItems.map((item) => {
      const originalParentId = item.transformParent?.parentItemId
      const duplicatedParentId = originalParentId
        ? duplicatedItemIdByOriginalId.get(originalParentId)
        : undefined
      return duplicatedParentId
        ? ({
            ...item,
            transformParent: { ...item.transformParent, parentItemId: duplicatedParentId },
          } as TimelineItem)
        : item
    })

    set((state) => {
      const nextItems = [...state.items, ...remappedItems]
      return withItemIndexes(nextItems, state)
    })
    return remappedItems
  },

  _trimItemStart: (id, trimAmount, options) => {
    let appliedDelta = 0
    set((state) => {
      const nextItems = state.items.map((item) => {
        if (item.id !== id) return item

        const timelineFps = useTimelineSettingsStore.getState().fps
        let { clampedAmount } = clampTrimAmount(item, 'start', trimAmount, timelineFps)
        if (!options?.skipAdjacentClamp) {
          const transitionLinkedIds = getTransitionLinkedIds(id)
          clampedAmount = clampToAdjacentItems(
            item,
            'start',
            clampedAmount,
            state.items,
            transitionLinkedIds,
          )
        }

        const newFrom = item.from + clampedAmount
        const newDuration = item.durationInFrames - clampedAmount

        if (newDuration <= 0) return item

        const roundedNewFrom = roundFrame(newFrom)
        appliedDelta = roundedNewFrom - item.from

        const sourceUpdate = calculateTrimSourceUpdate(
          item,
          'start',
          clampedAmount,
          newDuration,
          timelineFps,
        )

        const cueUpdate =
          item.type === 'subtitle'
            ? trimSubtitleCuesAtStart(item, clampedAmount, timelineFps)
            : null

        return {
          ...item,
          from: roundedNewFrom,
          durationInFrames: roundDuration(newDuration),
          ...sourceUpdate,
          ...(cueUpdate ?? {}),
        } as typeof item
      })
      return withItemIndexes(nextItems, state)
    })
    if (appliedDelta !== 0) {
      useKeyframesStore.getState()._shiftKeyframesForItem(id, -appliedDelta)
    }
  },

  _trimItemEnd: (id, trimAmount, options) =>
    set((state) => {
      const nextItems = state.items.map((item) => {
        if (item.id !== id) return item

        const timelineFps = useTimelineSettingsStore.getState().fps
        let { clampedAmount } = clampTrimAmount(item, 'end', trimAmount, timelineFps)
        if (!options?.skipAdjacentClamp) {
          const transitionLinkedIds = getTransitionLinkedIds(id)
          clampedAmount = clampToAdjacentItems(
            item,
            'end',
            clampedAmount,
            state.items,
            transitionLinkedIds,
          )
        }

        const newDuration = item.durationInFrames + clampedAmount
        if (newDuration <= 0) return item

        const sourceUpdate = calculateTrimSourceUpdate(
          item,
          'end',
          clampedAmount,
          newDuration,
          timelineFps,
        )

        const cueUpdate =
          item.type === 'subtitle' ? trimSubtitleCuesAtEnd(item, newDuration, timelineFps) : null

        return {
          ...item,
          durationInFrames: roundDuration(newDuration),
          ...sourceUpdate,
          ...(cueUpdate ?? {}),
        } as typeof item
      })
      return withItemIndexes(nextItems, state)
    }),

  _splitItem: (id, splitFrame) => {
    const state = get()
    const item = state.items.find((i) => i.id === id)
    if (!item) return null
    const splitAt = roundFrame(splitFrame)

    const itemStart = roundFrame(item.from)
    const itemDuration = roundDuration(item.durationInFrames)
    const itemEnd = itemStart + itemDuration

    if (splitAt <= itemStart || splitAt >= itemEnd) return null

    const leftDuration = splitAt - itemStart
    const rightDuration = itemEnd - splitAt
    const splitOriginId = item.originId ?? item.id

    const leftItem = {
      ...item,
      from: itemStart,
      originId: splitOriginId,
      durationInFrames: leftDuration,
    } as TimelineItem

    const rightItem = {
      ...item,
      id: crypto.randomUUID(),
      originId: splitOriginId,
      from: splitAt,
      durationInFrames: rightDuration,
    } as TimelineItem

    if (item.type === 'subtitle') {
      const timelineFps = useTimelineSettingsStore.getState().fps
      const splitSeconds = leftDuration / timelineFps
      const leftCues: typeof item.cues = []
      const rightCues: typeof item.cues = []
      for (const cue of item.cues) {
        const startsBeforeSplit = cue.startSeconds < splitSeconds
        const endsAfterSplit = cue.endSeconds > splitSeconds
        if (startsBeforeSplit && !endsAfterSplit) {
          leftCues.push(cue)
        } else if (!startsBeforeSplit) {
          rightCues.push({
            ...cue,
            startSeconds: cue.startSeconds - splitSeconds,
            endSeconds: cue.endSeconds - splitSeconds,
          })
        } else {
          leftCues.push({ ...cue, endSeconds: splitSeconds })
          rightCues.push({
            ...cue,
            id: `${cue.id}-r`,
            startSeconds: 0,
            endSeconds: cue.endSeconds - splitSeconds,
          })
        }
      }
      ;(leftItem as typeof item).cues = leftCues
      ;(rightItem as typeof item).cues = rightCues
    }

    if (isMediaItem(item)) {
      const timelineFps = useTimelineSettingsStore.getState().fps
      const { sourceStart, speed, sourceFps } = getSourceProperties(item)
      const effectiveSourceFps = sourceFps ?? timelineFps
      const boundaries = calculateSplitSourceBoundaries(
        sourceStart,
        leftDuration,
        rightDuration,
        speed,
        timelineFps,
        effectiveSourceFps,
      )

      if (item.isReversed === true) {
        const reversedSplit = splitReversedVideoTiming(item, leftDuration, timelineFps)
        if (reversedSplit !== null) {
          Object.assign(leftItem, reversedSplit.left)
          Object.assign(rightItem, reversedSplit.right)
        } else if (item.type === 'audio') {
          const projRate = toRate(timelineFps)
          const srcRate = toRate(effectiveSourceFps)
          const rateRatio =
            (srcRate.num * projRate.den) / Math.max(1, srcRate.den * projRate.num)
          const leftDelta = leftDuration * speed * rateRatio
          const totalDelta = (leftDuration + rightDuration) * speed * rateRatio
          const origEnd = item.sourceEnd ?? sourceStart + totalDelta
          const splitSourcePoint = Math.max(0, origEnd - leftDelta)
          ;(leftItem as typeof item).sourceStart = splitSourcePoint
          ;(leftItem as typeof item).sourceEnd = origEnd
          ;(rightItem as typeof item).sourceStart = sourceStart
          ;(rightItem as typeof item).sourceEnd = splitSourcePoint
        } else {
          const totalSourceFrames = boundaries.right.sourceEnd - sourceStart
          const leftSourceFrames = boundaries.left.sourceEnd - sourceStart
          const rightSourceFrames = totalSourceFrames - leftSourceFrames
          const splitSourcePoint = sourceStart + rightSourceFrames
          ;(leftItem as typeof item).sourceStart = splitSourcePoint
          ;(leftItem as typeof item).sourceEnd = boundaries.right.sourceEnd
          ;(rightItem as typeof item).sourceStart = sourceStart
          ;(rightItem as typeof item).sourceEnd = splitSourcePoint
        }

        if (item.reverseConformPreviewIsSourceLevel === true) {
          leftItem.reverseConformLocalStart = undefined
          rightItem.reverseConformLocalStart = undefined
        } else {
          const parentConformOffset = item.reverseConformLocalStart ?? 0
          leftItem.reverseConformLocalStart = parentConformOffset
          rightItem.reverseConformLocalStart = parentConformOffset + leftDuration
        }
      } else if (item.type === 'audio') {
        const projRate = toRate(timelineFps)
        const srcRate = toRate(effectiveSourceFps)
        const rateRatio =
          (srcRate.num * projRate.den) / Math.max(1, srcRate.den * projRate.num)
        const leftDelta = leftDuration * speed * rateRatio
        const totalDelta = (leftDuration + rightDuration) * speed * rateRatio
        const nextStart = Math.max(0, sourceStart + leftDelta)
        const nextEnd = Math.max(nextStart, sourceStart + totalDelta)
        ;(leftItem as typeof item).sourceStart = sourceStart
        ;(leftItem as typeof item).sourceEnd = nextStart
        ;(rightItem as typeof item).sourceStart = nextStart
        ;(rightItem as typeof item).sourceEnd = item.sourceEnd ?? nextEnd
      } else {
        ;(leftItem as typeof item).sourceStart = sourceStart
        ;(leftItem as typeof item).sourceEnd = boundaries.left.sourceEnd
        ;(rightItem as typeof item).sourceStart = boundaries.right.sourceStart
        ;(rightItem as typeof item).sourceEnd = boundaries.right.sourceEnd
        const exactSplit = splitClipTiming(item, leftDuration, timelineFps)
        if (exactSplit !== null) {
          Object.assign(leftItem, exactSplit.left)
          Object.assign(rightItem, exactSplit.right)
        }
      }

      getLog().debug(
        `_splitItem: Original sourceStart:${sourceStart} speed:${speed} leftDuration:${leftDuration} rightDuration:${rightDuration} reversed:${item.isReversed === true}`,
      )
      getLog().debug(
        `_splitItem: leftItem.sourceStart:${(leftItem as typeof item).sourceStart} leftItem.sourceEnd:${(leftItem as typeof item).sourceEnd} rightItem.sourceStart:${(rightItem as typeof item).sourceStart} rightItem.sourceEnd:${(rightItem as typeof item).sourceEnd}`,
      )
    }

    set((state) => {
      const nextItems = state.items
        .map((i) => (i.id === id ? normalizeFrameFields(leftItem) : i))
        .concat(normalizeFrameFields(rightItem))
      return withItemIndexes(nextItems, state)
    })

    return { leftItem: normalizeFrameFields(leftItem), rightItem: normalizeFrameFields(rightItem) }
  },

  _joinItems: (itemIds) =>
    set((state) => {
      if (itemIds.length < 2) return state

      const itemsToJoin = state.items
        .filter((i) => itemIds.includes(i.id))
        .sort((a, b) => a.from - b.from)

      if (itemsToJoin.length < 2) return state

      const firstItem = itemsToJoin[0]!
      const lastItem = itemsToJoin[itemsToJoin.length - 1]!
      const allSameType = itemsToJoin.every((i) => i.type === firstItem.type)
      const allSameTrack = itemsToJoin.every((i) => i.trackId === firstItem.trackId)

      if (!allSameType || !allSameTrack) return state

      const totalDuration = lastItem.from + lastItem.durationInFrames - firstItem.from

      const joinedItem = {
        ...firstItem,
        from: roundFrame(firstItem.from),
        durationInFrames: roundDuration(totalDuration),
        sourceEnd: lastItem.sourceEnd,
        trimEnd: lastItem.trimEnd,
        ...joinClipTiming(itemsToJoin, totalDuration),
      } as TimelineItem

      const idsToRemove = new Set(itemsToJoin.slice(1).map((i) => i.id))
      const nextItems = state.items
        .filter((i) => !idsToRemove.has(i.id))
        .map((i) => (i.id === firstItem.id ? normalizeFrameFields(joinedItem) : i))
      return withItemIndexes(nextItems, state)
    }),

  _rateStretchItem: (id, newFrom, newDuration, newSpeed, options) =>
    set((state) => {
      const finalDuration = roundDuration(newDuration)
      const timelineFps = useTimelineSettingsStore.getState().fps
      const nextItems = state.items.map((item) => {
        if (item.id !== id || !isRateStretchKind(item)) return item
        const updatedItem = rateStretchedItem(item, newFrom, finalDuration, newSpeed, timelineFps)
        return retimedClip(item, updatedItem, options, timelineFps)
      })
      return withItemIndexes(nextItems, state)
    }),

  _updateItemTransform: (id, transform) =>
    set((state) => {
      const nextItems = state.items.map((item) => {
        if (item.id !== id) return item
        if (!('transform' in item)) return item

        return {
          ...item,
          transform: { ...item.transform, ...transform },
        } as typeof item
      })
      return withItemIndexes(nextItems, state)
    }),

  _resetItemTransform: (id) =>
    set((state) => {
      const nextItems = state.items.map((item) => {
        if (item.id !== id) return item
        if (!('transform' in item)) return item

        const updatedItem = {
          ...item,
          transform: {
            x: 0,
            y: 0,
            scale: 1,
            rotation: 0,
          },
        }
        return updatedItem as TimelineItem
      })
      return withItemIndexes(nextItems, state)
    }),

  _updateItemsTransform: (ids, transform) =>
    set((state) => {
      const idsSet = new Set(ids)
      const nextItems = state.items.map((item) => {
        if (!idsSet.has(item.id)) return item
        if (!('transform' in item)) return item

        return {
          ...item,
          transform: { ...item.transform, ...transform },
        } as typeof item
      })
      return withItemIndexes(nextItems, state)
    }),

  _updateItemsTransformMap: (transformsMap, itemUpdates) =>
    set((state) => {
      const nextItems = state.items.map((item) => {
        const transform = transformsMap.get(item.id)
        const updates = itemUpdates?.get(item.id)
        if (!transform && !updates) return item

        const updatedItem = updates
          ? normalizeFrameFields({
              ...item,
              ...normalizeItemUpdates(updates, item.type === 'audio'),
            } as typeof item)
          : item
        if (!transform || !('transform' in item)) return updatedItem

        return normalizeFrameFields({
          ...updatedItem,
          transform: { ...item.transform, ...transform },
        } as typeof item)
      })
      return withItemIndexes(nextItems, state)
    }),

  _addEffect: (itemId, effect) =>
    set((state) =>
      updateVisualItemEffects(state, itemId, (effects) => {
        const newEffect: ItemEffect = {
          id: crypto.randomUUID(),
          effect,
          enabled: true,
        }
        return [...effects, newEffect]
      }),
    ),

  _addEffects: (updates) =>
    set((state) => {
      const updateMap = new Map(updates.map((u) => [u.itemId, u.effects]))

      const nextItems = state.items.map((item) => {
        const effectsToAdd = updateMap.get(item.id)
        if (!effectsToAdd) return item
        if (item.type === 'audio') return item

        const currentEffects = item.effects || []
        const newEffects: ItemEffect[] = effectsToAdd.map((effect) => ({
          id: crypto.randomUUID(),
          effect,
          enabled: true,
        }))

        return {
          ...item,
          effects: [...currentEffects, ...newEffects],
        } as typeof item
      })
      return withItemIndexes(nextItems, state)
    }),

  _updateEffect: (itemId, effectId, updates) =>
    set((state) =>
      updateVisualItemEffects(state, itemId, (effects) =>
        effects.map((effectItem) =>
          effectItem.id === effectId
            ? {
                ...effectItem,
                ...(updates.effect && { effect: updates.effect }),
                ...(updates.enabled !== undefined && { enabled: updates.enabled }),
              }
            : effectItem,
        ),
      ),
    ),

  _removeEffect: (itemId, effectId) =>
    set((state) =>
      updateVisualItemEffects(state, itemId, (effects) =>
        effects.filter((effectItem) => effectItem.id !== effectId),
      ),
    ),

  _toggleEffect: (itemId, effectId) =>
    set((state) =>
      updateVisualItemEffects(state, itemId, (effects) =>
        effects.map((effectItem) =>
          effectItem.id === effectId ? { ...effectItem, enabled: !effectItem.enabled } : effectItem,
        ),
      ),
    ),

  _setItemEffects: (updates) =>
    set((state) => {
      const updateMap = new Map(updates.map((u) => [u.itemId, u.effects]))

      const nextItems = state.items.map((item) => {
        const nextEffects = updateMap.get(item.id)
        if (!nextEffects) return item
        if (item.type === 'audio') return item

        return {
          ...item,
          effects: nextEffects,
        } as typeof item
      })

      return withItemIndexes(nextItems, state)
    }),
}))

let prevItemsRef = useItemsStore.getState().items
let prevItemsMediaDependencyIds = useItemsStore.getState().mediaDependencyIds
let prevItemsMediaDependencyKey = buildMediaDependencyKey(prevItemsMediaDependencyIds)
useItemsStore.subscribe((state) => {
  if (state.items === prevItemsRef) {
    return
  }
  prevItemsRef = state.items
  const nextMediaDependencyIds = buildItemsMediaDependencyIds(state.items)
  const nextMediaDependencyKey = buildMediaDependencyKey(nextMediaDependencyIds)
  if (nextMediaDependencyKey === prevItemsMediaDependencyKey) {
    return
  }
  prevItemsMediaDependencyIds = nextMediaDependencyIds
  prevItemsMediaDependencyKey = nextMediaDependencyKey
  useItemsStore.setState({
    mediaDependencyIds: prevItemsMediaDependencyIds,
    mediaDependencyVersion: state.mediaDependencyVersion + 1,
  })
})

function syncInOutPointsToTimelineBounds(items: TimelineItem[], fps: number) {
  const markersState = useMarkersStore.getState()
  const sanitizedInOutPoints = sanitizeInOutPoints({
    inPoint: markersState.inPoint,
    outPoint: markersState.outPoint,
    maxFrame: getEffectiveTimelineMaxFrame(items, fps),
  })

  if (
    sanitizedInOutPoints.inPoint === markersState.inPoint &&
    sanitizedInOutPoints.outPoint === markersState.outPoint
  ) {
    return
  }

  useMarkersStore.setState({
    inPoint: sanitizedInOutPoints.inPoint,
    outPoint: sanitizedInOutPoints.outPoint,
  })
}

let prevMaxItemEndFrame = useItemsStore.getState().maxItemEndFrame
useItemsStore.subscribe((state) => {
  if (state.maxItemEndFrame === prevMaxItemEndFrame) {
    return
  }

  prevMaxItemEndFrame = state.maxItemEndFrame
  syncInOutPointsToTimelineBounds(state.items, useTimelineSettingsStore.getState().fps)
})

useTimelineSettingsStore.subscribe((state, prevState) => {
  if (state.fps === prevState.fps) {
    return
  }

  syncInOutPointsToTimelineBounds(useItemsStore.getState().items, state.fps)
})
