import { create } from 'zustand'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { TransformProperties } from '@/types/transform'
import type { VisualEffect, ItemEffect } from '@/types/effects'
export type { RateStretchOptions } from '@/studio/speed'
import { isCompositionWrapperItem, wouldCreateCompositionCycle } from '../utils/composition-graph'
import { normalizeClassicTrackNames } from '../utils/classic-tracks'
import { pruneEmptyLayerGroups } from '../utils/group-utils'
import { resolveTrackHeight } from '../utils/track-heights'
import { getActiveCompositionId } from './composition-navigation-active'
import { useCompositionsStore } from './compositions-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useMarkersStore } from './markers-store'
import { getEffectiveTimelineMaxFrame, sanitizeInOutPoints } from '../utils/in-out-points'
import {
  normalizeFrameFields,
  normalizeItemUpdates,
  normalizeTrack,
  roundFrame,
} from './items-store-normalize'
import {
  buildItemsMediaDependencyIds,
  buildMediaDependencyKey,
  withItemIndexes,
} from './items-store-indexes'
import type { ItemsIndexState } from './items-store-indexes'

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

  _moveItem: (id: string, newFrom: number, newTrackId?: string) => void
  _moveItems: (updates: Array<{ id: string; from: number; trackId?: string }>) => void
  _duplicateItems: (
    itemIds: string[],
    positions: Array<{ from: number; trackId: string }>,
  ) => TimelineItem[]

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
