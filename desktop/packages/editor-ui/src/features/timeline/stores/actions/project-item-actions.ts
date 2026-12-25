import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useCompositionsStore } from '../compositions-store'
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { useSelectionStore } from '@/shared/state/selection'
import { getLinkedItems } from '../../utils/linked-items'
import {
  applyTransitionRepairs,
  getCurrentTimelineSnapshot,
  getEffectiveCompositions,
  getRootTimelineSnapshot,
  serializeItemPatchesForSession,
  submitTyped,
  type TimelineSnapshotLike,
} from './shared'

export interface MediaDeletionImpact {
  itemIds: string[]
  rootReferenceCount: number
  nestedReferenceCount: number
  totalReferenceCount: number
}

function isMediaReferenceItem(item: TimelineItem, mediaIds: ReadonlySet<string>): boolean {
  return !!item.mediaId && mediaIds.has(item.mediaId)
}

function collectMediaReferenceItemIds(
  items: TimelineItem[],
  mediaIds: ReadonlySet<string>,
): string[] {
  return items.filter((item) => isMediaReferenceItem(item, mediaIds)).map((item) => item.id)
}

function shouldCountLogicalMediaReference(
  item: TimelineItem,
  items: TimelineItem[],
  mediaIds: ReadonlySet<string>,
): boolean {
  if (!isMediaReferenceItem(item, mediaIds)) {
    return false
  }

  if (item.type !== 'audio') {
    return true
  }

  const linkedItems = getLinkedItems(items, item.id)
  return !linkedItems.some(
    (linkedItem) =>
      linkedItem.id !== item.id &&
      linkedItem.type !== 'audio' &&
      isMediaReferenceItem(linkedItem, mediaIds),
  )
}

function countLogicalMediaReferences(items: TimelineItem[], mediaIds: ReadonlySet<string>): number {
  return items.filter((item) => shouldCountLogicalMediaReference(item, items, mediaIds)).length
}

function sanitizeSnapshotByItemIds<TSnapshot extends TimelineSnapshotLike>(
  snapshot: TSnapshot,
  targetIds: ReadonlySet<string>,
): TSnapshot & { removedItemIds: string[] } {
  const removedItemIds = snapshot.items
    .filter((item) => targetIds.has(item.id))
    .map((item) => item.id)

  if (removedItemIds.length === 0) {
    return {
      ...snapshot,
      removedItemIds,
    }
  }

  const removedIdSet = new Set(removedItemIds)
  return {
    ...snapshot,
    items: snapshot.items.filter((item) => !removedIdSet.has(item.id)),
    transitions: snapshot.transitions.filter(
      (transition) =>
        !removedIdSet.has(transition.leftClipId) && !removedIdSet.has(transition.rightClipId),
    ),
    keyframes: snapshot.keyframes.filter((keyframe) => !removedIdSet.has(keyframe.itemId)),
    removedItemIds,
  }
}

function applyItemUpdatesBatch(
  items: TimelineItem[],
  updatesById: ReadonlyMap<string, Partial<TimelineItem>>,
): {
  items: TimelineItem[]
  changed: boolean
} {
  let changed = false
  const nextItems = items.map((item) => {
    const updates = updatesById.get(item.id)
    if (!updates) {
      return item
    }

    changed = true
    return {
      ...item,
      ...updates,
    } as TimelineItem
  })

  return {
    items: changed ? nextItems : items,
    changed,
  }
}

export function getMediaDeletionImpact(mediaIds: string[]): MediaDeletionImpact {
  const targetMediaIds = new Set(mediaIds.filter(Boolean))
  if (targetMediaIds.size === 0) {
    return {
      itemIds: [],
      rootReferenceCount: 0,
      nestedReferenceCount: 0,
      totalReferenceCount: 0,
    }
  }

  const currentSnapshot = getCurrentTimelineSnapshot()
  const rootSnapshot = getRootTimelineSnapshot(currentSnapshot)
  const rootItemIds = collectMediaReferenceItemIds(rootSnapshot.items, targetMediaIds)
  const nestedItemIds = getEffectiveCompositions(currentSnapshot).flatMap((composition) =>
    collectMediaReferenceItemIds(composition.items, targetMediaIds),
  )
  const itemIds = Array.from(new Set([...rootItemIds, ...nestedItemIds]))
  const rootReferenceCount = countLogicalMediaReferences(rootSnapshot.items, targetMediaIds)
  const nestedReferenceCount = getEffectiveCompositions(currentSnapshot).reduce(
    (count, composition) => count + countLogicalMediaReferences(composition.items, targetMediaIds),
    0,
  )

  return {
    itemIds,
    rootReferenceCount,
    nestedReferenceCount,
    totalReferenceCount: rootReferenceCount + nestedReferenceCount,
  }
}

export function removeProjectItems(itemIds: string[]): boolean {
  const targetIds = Array.from(new Set(itemIds.filter(Boolean)))
  if (targetIds.length === 0) return false

  const targetIdSet = new Set(targetIds)
  const currentSnapshot = getCurrentTimelineSnapshot()
  const rootSnapshot = getRootTimelineSnapshot(currentSnapshot)
  const effectiveCompositions = getEffectiveCompositions(currentSnapshot)
  const commands: EditorCommand[] = []

  const rootMatches = rootSnapshot.items
    .filter((item) => targetIdSet.has(item.id))
    .map((item) => item.id)
  if (rootMatches.length > 0) {
    commands.push({
      op: 'removeItems',
      composition_id: null,
      item_ids: rootMatches,
      repair_transitions: false,
    })
  }
  for (const comp of effectiveCompositions) {
    const matches = comp.items
      .filter((item) => targetIdSet.has(item.id))
      .map((item) => item.id)
    if (matches.length > 0) {
      commands.push({
        op: 'removeItems',
        composition_id: comp.id,
        item_ids: matches,
        repair_transitions: false,
      })
    }
  }
  if (commands.length === 0) return false

  return submitTyped(
    'REMOVE_PROJECT_ITEMS',
    commands,
    {
      crossScope: true,
      payload: { itemIds: targetIds },
      optimisticApply: () => {
        const sanitizedCurrent = sanitizeSnapshotByItemIds(currentSnapshot, targetIdSet)
        let removedAny = sanitizedCurrent.removedItemIds.length > 0

        if (sanitizedCurrent.removedItemIds.length > 0) {
          useItemsStore.getState().setItems(sanitizedCurrent.items)
          useTransitionsStore.getState().setTransitions(sanitizedCurrent.transitions)
          useKeyframesStore.getState().setKeyframes(sanitizedCurrent.keyframes)
        }

        const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
        const nextCompositions = useCompositionsStore.getState().compositions.map((composition) => {
          if (composition.id === activeCompositionId && sanitizedCurrent.removedItemIds.length > 0) {
            return {
              ...composition,
              items: sanitizedCurrent.items,
              tracks: sanitizedCurrent.tracks,
              transitions: sanitizedCurrent.transitions,
              keyframes: sanitizedCurrent.keyframes,
            }
          }

          const baseSnapshot: TimelineSnapshotLike =
            composition.id === activeCompositionId
              ? {
                  items: sanitizedCurrent.items,
                  tracks: sanitizedCurrent.tracks,
                  transitions: sanitizedCurrent.transitions,
                  keyframes: sanitizedCurrent.keyframes,
                }
              : {
                  items: composition.items,
                  tracks: composition.tracks,
                  transitions: composition.transitions,
                  keyframes: composition.keyframes,
                }

          const sanitizedComposition = sanitizeSnapshotByItemIds(baseSnapshot, targetIdSet)
          if (sanitizedComposition.removedItemIds.length > 0) {
            removedAny = true
          }

          return sanitizedComposition.removedItemIds.length === 0
            ? composition
            : {
                ...composition,
                items: sanitizedComposition.items,
                tracks: sanitizedComposition.tracks,
                transitions: sanitizedComposition.transitions,
                keyframes: sanitizedComposition.keyframes,
              }
        })

        const latestNavState = useCompositionNavigationStore.getState()
        const nextStashStack = latestNavState.stashStack.map((stash) => {
          const sanitizedStash = sanitizeSnapshotByItemIds(stash, targetIdSet)
          if (sanitizedStash.removedItemIds.length > 0) {
            removedAny = true
          }

          return sanitizedStash.removedItemIds.length === 0
            ? stash
            : {
                ...stash,
                items: sanitizedStash.items,
                transitions: sanitizedStash.transitions,
                keyframes: sanitizedStash.keyframes,
              }
        })

        const mainHolder = latestNavState.mainHolder
        let nextMainHolder = mainHolder
        if (mainHolder) {
          const sanitizedMain = sanitizeSnapshotByItemIds(mainHolder, targetIdSet)
          if (sanitizedMain.removedItemIds.length > 0) {
            removedAny = true
            nextMainHolder = {
              ...mainHolder,
              items: sanitizedMain.items,
              transitions: sanitizedMain.transitions,
              keyframes: sanitizedMain.keyframes,
            }
          }
        }

        if (removedAny) {
          useCompositionsStore.getState().setCompositions(nextCompositions)
          useCompositionNavigationStore.setState((state) => ({
            ...state,
            stashStack: nextStashStack,
            mainHolder: nextMainHolder,
          }))
          useSelectionStore.getState().clearSelection()
          useTimelineSettingsStore.getState().markDirty()
        }

        return removedAny
      },
    },
  )
}

export interface ProjectItemUpdateEntry {
  itemId: string
  updates: Partial<TimelineItem>
}

export function updateProjectItems(
  entries: readonly ProjectItemUpdateEntry[],
  options?: {
    commandType?: string
    media?: Record<string, string>
  },
): boolean {
  const updatesById = new Map<string, Partial<TimelineItem>>()
  for (const entry of entries) {
    if (!entry.itemId) continue
    const prev = updatesById.get(entry.itemId)
    updatesById.set(entry.itemId, prev ? { ...prev, ...entry.updates } : entry.updates)
  }
  if (updatesById.size === 0) return false

  const currentSnapshot = getCurrentTimelineSnapshot()
  const rootSnapshot = getRootTimelineSnapshot(currentSnapshot)
  const effectiveCompositions = getEffectiveCompositions(currentSnapshot)
  const hasPositionChange = (patches: readonly Partial<TimelineItem>[]) =>
    patches.some((u) => 'from' in u || 'durationInFrames' in u || 'trackId' in u)
  const commands: EditorCommand[] = []

  const rootPatches: Array<Partial<TimelineItem> & { id: string }> = []
  for (const item of rootSnapshot.items) {
    const updates = updatesById.get(item.id)
    if (updates) rootPatches.push({ ...updates, id: item.id })
  }
  if (rootPatches.length > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: null,
      patches_json: serializeItemPatchesForSession(rootPatches),
      repair_transitions: hasPositionChange(rootPatches),
    })
  }
  for (const comp of effectiveCompositions) {
    const compPatches: Array<Partial<TimelineItem> & { id: string }> = []
    for (const item of comp.items) {
      const updates = updatesById.get(item.id)
      if (updates) compPatches.push({ ...updates, id: item.id })
    }
    if (compPatches.length > 0) {
      commands.push({
        op: 'patchItems',
        composition_id: comp.id,
        patches_json: serializeItemPatchesForSession(compPatches),
        repair_transitions: hasPositionChange(compPatches),
      })
    }
  }
  if (commands.length === 0) return false

  const positionChanged = hasPositionChange(Array.from(updatesById.values()))
  const updatedIds = Array.from(updatesById.keys())

  return submitTyped(
    options?.commandType ?? 'UPDATE_PROJECT_ITEM',
    commands,
    {
      crossScope: true,
      ...(options?.media && Object.keys(options.media).length > 0 ? { media: options.media } : {}),
      payload:
        updatedIds.length === 1
          ? { itemId: updatedIds[0], updates: updatesById.get(updatedIds[0]!) }
          : { itemIds: updatedIds },
      optimisticApply: () => {
        const updatedCurrent = applyItemUpdatesBatch(currentSnapshot.items, updatesById)
        let changed = updatedCurrent.changed

        if (updatedCurrent.changed) {
          useItemsStore.getState().setItems(updatedCurrent.items)
        }

        const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
        const nextCompositions = useCompositionsStore.getState().compositions.map((composition) => {
          if (composition.id === activeCompositionId && updatedCurrent.changed) {
            return {
              ...composition,
              items: updatedCurrent.items,
            }
          }

          const sourceItems =
            composition.id === activeCompositionId ? updatedCurrent.items : composition.items
          const nextItems = applyItemUpdatesBatch(sourceItems, updatesById)
          if (nextItems.changed) {
            changed = true
          }

          return nextItems.changed
            ? {
                ...composition,
                items: nextItems.items,
              }
            : composition
        })

        const latestNavState = useCompositionNavigationStore.getState()
        const nextStashStack = latestNavState.stashStack.map((stash) => {
          const nextItems = applyItemUpdatesBatch(stash.items, updatesById)
          if (nextItems.changed) {
            changed = true
          }

          return nextItems.changed
            ? {
                ...stash,
                items: nextItems.items,
              }
            : stash
        })

        const mainHolder = latestNavState.mainHolder
        let nextMainHolder = mainHolder
        if (mainHolder) {
          const nextItems = applyItemUpdatesBatch(mainHolder.items, updatesById)
          if (nextItems.changed) {
            changed = true
            nextMainHolder = { ...mainHolder, items: nextItems.items }
          }
        }

        if (!changed) {
          return false
        }

        useCompositionsStore.getState().setCompositions(nextCompositions)
        useCompositionNavigationStore.setState((state) => ({
          ...state,
          stashStack: nextStashStack,
          mainHolder: nextMainHolder,
        }))

        if (positionChanged && updatedCurrent.changed) {
          applyTransitionRepairs(updatedIds)
        }

        useTimelineSettingsStore.getState().markDirty()
        return true
      },
    },
  )
}

export function updateProjectItem(itemId: string, updates: Partial<TimelineItem>): boolean {
  if (!itemId) return false
  return updateProjectItems([{ itemId, updates }])
}
