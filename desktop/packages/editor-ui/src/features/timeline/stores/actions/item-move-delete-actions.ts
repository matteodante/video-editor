import type { EditorCommand } from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import type { TimelineTrack } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useEditorStore } from '@/shared/state/editor'
import { emitUiSound } from '@/shared/ui/ui-sound'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { notifyRefusedChange } from '../session-refusal'
import {
  applyTransitionRepairs,
  reportSessionTransitionBreakages,
  serializeTracksForSession,
  submitTyped,
  warnIfOverlapping,
} from './shared'
import { roundFrame } from '../items-store-normalize'
import { buildLinkedLeftShiftUpdates, expandIdsWithLinkedItems } from './linked-edit'
import { isTrackSyncLockEnabled } from '../../utils/track-sync-lock'
import { pruneEmptyLayerGroupHierarchy, resolveEffectiveTrackStates } from '../../utils/group-utils'
import { reconcileTimelineSelection } from '../session-projection'

function isLinkedSelectionEnabled(): boolean {
  return useEditorStore.getState().linkedSelectionEnabled
}

function pruneLayerGroupsAfterItemRemoval(): void {
  const store = useItemsStore.getState()
  const nextTracks = pruneEmptyLayerGroupHierarchy(store.tracks, store.items)
  if (nextTracks.length !== store.tracks.length) {
    store.setTracks(nextTracks)
  }
}

export function removeItems(
  ids: string[],
  pruneEmptyTrackIds: readonly string[] = [],
  afterCommitUi?: () => void,
): void {
  const initialStore = useItemsStore.getState()
  const locked = new Set(resolveEffectiveTrackStates(initialStore.tracks).filter((t) => t.locked).map((t) => t.id))
  const editable = (id: string) => {
    const item = initialStore.itemById[id]
    return item !== undefined && !locked.has(item.trackId)
  }
  // A stale selection on a locked track must not delete its unlocked partner. A linked
  // partner or caption on a locked track must also survive expansion of an editable selection.
  const expandedIds = expandIdsWithLinkedItems(
    initialStore.items,
    ids.filter(editable),
    isLinkedSelectionEnabled(),
  ).filter(editable)
  if (expandedIds.length === 0) return

  const expandedSet = new Set(expandedIds)
  const remainingItems = initialStore.items.filter((item) => !expandedSet.has(item.id))
  // A Motion row represents one item, even when several rows share a track.
  const removable = new Set(pruneEmptyTrackIds)
  for (const item of remainingItems) removable.delete(item.trackId)
  const retainedTracks = removable.size
    ? initialStore.tracks.filter((track) => locked.has(track.id) || track.isGroup || !removable.has(track.id))
    : initialStore.tracks
  const prunedTracks = pruneEmptyLayerGroupHierarchy(retainedTracks, remainingItems)
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'removeItems',
      composition_id: compId,
      item_ids: expandedIds,
      repair_transitions: false,
    },
  ]
  if (prunedTracks.length !== initialStore.tracks.length) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(prunedTracks),
      prune_orphans: false,
    })
  }

  submitTyped('REMOVE_ITEMS', commands, {
    payload: { ids: expandedIds },
    afterCommitUi,
    optimisticApply: () => {
      useItemsStore.getState()._removeItems(expandedIds)

      useTransitionsStore.getState()._removeTransitionsForItems(expandedIds)

      useKeyframesStore.getState()._removeKeyframesForItems(expandedIds)

      if (prunedTracks.length !== initialStore.tracks.length) {
        useItemsStore.getState().setTracks(prunedTracks)
      }
      reconcileTimelineSelection()
      useTimelineSettingsStore.getState().markDirty()
    },
  })

  emitUiSound('delete')
}

export async function rippleDeleteItems(
  ids: string[],
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const { items, tracks } = useItemsStore.getState()
  const linkedSelectionEnabled = isLinkedSelectionEnabled()
  const effective = resolveEffectiveTrackStates(tracks)
  const lockedTrackIds = effective.filter((track) => track.locked).map((track) => track.id)
  const lockedTrackSet = new Set(lockedTrackIds)
  const requestedIds = new Set(ids)
  const itemById = new Map(items.map((item) => [item.id, item]))
  const expandedIds = expandIdsWithLinkedItems(items, ids, linkedSelectionEnabled).filter((id) => {
    if (requestedIds.has(id)) return true
    const item = itemById.get(id)
    return item !== undefined && !lockedTrackSet.has(item.trackId)
  })
  if (expandedIds.length === 0) return

  const syncLockedTrackIds = effective
    .filter((track) => !track.locked && isTrackSyncLockEnabled(track))
    .map((track) => track.id)
  const transitionsBefore = useTransitionsStore.getState().transitions
  const deletedIdSet = new Set(expandedIds)
  const deletedTrackIds = new Set(
    expandedIds
      .map((id) => itemById.get(id)?.trackId)
      .filter((trackId): trackId is string => typeof trackId === 'string'),
  )
  const trackNameById = new Map(tracks.map((track) => [track.id, track.name]))

  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'rippleDeleteItems',
        composition_id: getActiveSessionCompositionId(),
        item_ids: expandedIds,
        sync_locked_track_ids: syncLockedTrackIds,
        locked_track_ids: lockedTrackIds,
        linked_selection: linkedSelectionEnabled,
      },
      { type: 'RIPPLE_DELETE_ITEMS', payload: { ids: expandedIds } },
    )
    if (!delta) return
    pruneLayerGroupsAfterItemRemoval()
    useTimelineSettingsStore.getState().markDirty()
    reportSessionTransitionBreakages(delta, transitionsBefore)
    emitUiSound('delete')

    const itemsAfterById = useItemsStore.getState().itemById
    const splitOriginIds = new Set((delta.splitOrigins ?? []).map(([originId]) => originId))
    let syncCutCount = 0
    const affectedTrackNames: string[] = []
    const seenTrackIds = new Set<string>()
    for (const beforeItem of items) {
      if (deletedIdSet.has(beforeItem.id) || deletedTrackIds.has(beforeItem.trackId)) {
        continue
      }
      const afterItem = itemsAfterById[beforeItem.id]
      const wasCutOrRemoved =
        afterItem === undefined ||
        splitOriginIds.has(beforeItem.id) ||
        afterItem.durationInFrames < beforeItem.durationInFrames
      if (!wasCutOrRemoved) continue
      syncCutCount += 1
      if (!seenTrackIds.has(beforeItem.trackId)) {
        seenTrackIds.add(beforeItem.trackId)
        affectedTrackNames.push(trackNameById.get(beforeItem.trackId) ?? beforeItem.trackId)
      }
    }
    if (syncCutCount > 0) {
      toast.info(
        i18n.t('timeline.rippleDelete.syncLockCut', {
          count: syncCutCount,
          track: affectedTrackNames.join(', '),
          defaultValue:
            'Also cut {{count}} clips on {{track}} because sync lock is on',
        }),
        {
          action: {
            label: i18n.t('timeline.header.undo'),
            onClick: () => void useSessionStore.getState().undo().catch(notifyRefusedChange),
          },
        },
      )
    }
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export async function closeGapAtPosition(
  trackId: string,
  frame: number,
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const { items, tracks } = useItemsStore.getState()
  const targetFrame = Math.max(0, Math.round(frame))
  const trackItems = items
    .filter((item) => item.trackId === trackId)
    .sort((left, right) => left.from - right.from)

  if (trackItems.length === 0) return

  let gapStart = 0
  let gapEnd = 0

  for (const item of trackItems) {
    if (targetFrame >= gapStart && targetFrame < item.from) {
      gapEnd = item.from
      break
    }
    gapStart = Math.max(gapStart, item.from + item.durationInFrames)
  }

  if (gapEnd <= gapStart) return
  if (!trackItems.some((item) => item.from >= gapEnd)) return

  const effective = resolveEffectiveTrackStates(tracks)
  const lockedTrackIds = effective.filter((track) => track.locked).map((track) => track.id)
  const syncLockedTrackIds = effective
    .filter((track) => !track.locked && isTrackSyncLockEnabled(track))
    .map((track) => track.id)
  const transitionsBefore = useTransitionsStore.getState().transitions

  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'closeGap',
        composition_id: getActiveSessionCompositionId(),
        track_id: trackId,
        frame: targetFrame,
        sync_locked_track_ids: syncLockedTrackIds,
        locked_track_ids: lockedTrackIds,
      },
      { type: 'CLOSE_GAP', payload: { trackId, frame: targetFrame } },
    )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export function closeAllGapsOnTrack(trackId: string): void {
  const items = useItemsStore.getState().items
  const trackItems = items
    .filter((item) => item.trackId === trackId)
    .sort((left, right) => left.from - right.from)

  if (trackItems.length === 0) return

  let cursor = 0
  const baseShiftByItemId = new Map<string, number>()
  for (const item of trackItems) {
    const newFrom = item.from > cursor ? cursor : item.from
    const shiftAmount = item.from - newFrom
    if (shiftAmount > 0) {
      baseShiftByItemId.set(item.id, shiftAmount)
    }
    cursor = newFrom + item.durationInFrames
  }

  const updates = buildLinkedLeftShiftUpdates(items, baseShiftByItemId, isLinkedSelectionEnabled())
  if (updates.length === 0) return

  submitTyped(
    'CLOSE_ALL_GAPS',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: updates.map((u) => ({ item_id: u.id, new_from: Math.max(0, roundFrame(u.from)) })),
      repair_transitions: true,
    },
    {
      payload: { trackId },
      optimisticApply: () => {
        useItemsStore.getState()._moveItems(updates)
        applyTransitionRepairs(updates.map((update) => update.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function trackPushItems(anchorId: string, delta: number): void {
  if (delta === 0) return

  const items = useItemsStore.getState().items
  const anchor = items.find((i) => i.id === anchorId)
  if (!anchor) return

  const cutFrame = anchor.from

  const updates: Array<{ id: string; from: number }> = []
  for (const ti of items) {
    if (ti.from >= cutFrame) {
      updates.push({ id: ti.id, from: Math.max(0, roundFrame(ti.from + delta)) })
    }
  }

  if (updates.length === 0) return

  submitTyped(
    'TRACK_PUSH',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: updates.map((u) => ({ item_id: u.id, new_from: u.from })),
      repair_transitions: true,
    },
    {
      payload: { anchorId, delta },
      optimisticApply: () => {
        useItemsStore.getState()._moveItems(updates)
        applyTransitionRepairs(updates.map((u) => u.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function moveItem(id: string, newFrom: number, newTrackId?: string): void {
  if (!useItemsStore.getState().itemById[id]) return
  const clampedFrom = Math.max(0, roundFrame(newFrom))

  submitTyped(
    'MOVE_ITEM',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: [
        {
          item_id: id,
          new_from: clampedFrom,
          ...(newTrackId !== undefined ? { new_track_id: newTrackId } : {}),
        },
      ],
      repair_transitions: true,
    },
    {
      payload: { id, newFrom: clampedFrom, newTrackId },
      optimisticApply: () => {
        useItemsStore.getState()._moveItem(id, clampedFrom, newTrackId)

        applyTransitionRepairs([id])

        useTimelineSettingsStore.getState().markDirty()
        warnIfOverlapping('MOVE_ITEM')
      },
    },
  )
}

export function moveItems(updates: Array<{ id: string; from: number; trackId?: string }>): void {
  const itemById = useItemsStore.getState().itemById
  const dedupedById = new Map<string, { id: string; from: number; trackId?: string }>()
  for (const u of updates) {
    if (itemById[u.id] === undefined) continue
    const prev = dedupedById.get(u.id)
    dedupedById.set(u.id, {
      id: u.id,
      from: Math.max(0, roundFrame(u.from)),
      trackId: u.trackId ?? prev?.trackId,
    })
  }
  const validUpdates = Array.from(dedupedById.values())
  if (validUpdates.length === 0) return

  submitTyped(
    'MOVE_ITEMS',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: validUpdates.map((u) => ({
        item_id: u.id,
        new_from: u.from,
        ...(u.trackId !== undefined ? { new_track_id: u.trackId } : {}),
      })),
      repair_transitions: true,
    },
    {
      payload: { count: validUpdates.length },
      optimisticApply: () => {
        useItemsStore.getState()._moveItems(validUpdates)

        const movedItemIds = new Set(validUpdates.map((u) => u.id))
        const items = useItemsStore.getState().items
        const transitions = useTransitionsStore.getState().transitions

        const updatedTransitions = transitions.map((t) => {
          const leftMoved = movedItemIds.has(t.leftClipId)
          const rightMoved = movedItemIds.has(t.rightClipId)

          if (leftMoved && rightMoved) {
            const leftClip = items.find((i) => i.id === t.leftClipId)
            const rightClip = items.find((i) => i.id === t.rightClipId)

            if (leftClip && rightClip && leftClip.trackId === rightClip.trackId) {
              return { ...t, trackId: leftClip.trackId }
            }
          }
          return t
        })

        useTransitionsStore.getState().setTransitions(updatedTransitions)
        applyTransitionRepairs(validUpdates.map((u) => u.id))

        useTimelineSettingsStore.getState().markDirty()
        warnIfOverlapping('MOVE_ITEMS')
      },
    },
  )
}

export function moveItemsWithTrackChanges(
  tracks: TimelineTrack[],
  updates: Array<{ id: string; from: number; trackId?: string }>,
): void {
  const itemById = useItemsStore.getState().itemById
  const dedupedById = new Map<string, { id: string; from: number; trackId?: string }>()
  for (const u of updates) {
    if (itemById[u.id] === undefined) continue
    const prev = dedupedById.get(u.id)
    dedupedById.set(u.id, {
      id: u.id,
      from: Math.max(0, roundFrame(u.from)),
      trackId: u.trackId ?? prev?.trackId,
    })
  }
  const validUpdates = Array.from(dedupedById.values())
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: false,
    },
  ]
  if (validUpdates.length > 0) {
    commands.push({
      op: 'moveItems',
      composition_id: compId,
      moves: validUpdates.map((u) => ({
        item_id: u.id,
        new_from: u.from,
        ...(u.trackId !== undefined ? { new_track_id: u.trackId } : {}),
      })),
      repair_transitions: true,
    })
  }

  submitTyped('MOVE_ITEMS_WITH_TRACKS', commands, {
    payload: { count: validUpdates.length, trackCount: tracks.length },
    optimisticApply: () => {
      useItemsStore.getState().setTracks(tracks)
      useItemsStore.getState()._moveItems(validUpdates)

      const movedItemIds = new Set(validUpdates.map((u) => u.id))
      const items = useItemsStore.getState().items
      const transitions = useTransitionsStore.getState().transitions

      const updatedTransitions = transitions.map((t) => {
        const leftMoved = movedItemIds.has(t.leftClipId)
        const rightMoved = movedItemIds.has(t.rightClipId)

        if (leftMoved && rightMoved) {
          const leftClip = items.find((i) => i.id === t.leftClipId)
          const rightClip = items.find((i) => i.id === t.rightClipId)

          if (leftClip && rightClip && leftClip.trackId === rightClip.trackId) {
            return { ...t, trackId: leftClip.trackId }
          }
        }
        return t
      })

      useTransitionsStore.getState().setTransitions(updatedTransitions)
      applyTransitionRepairs(validUpdates.map((u) => u.id))
      useTimelineSettingsStore.getState().markDirty()
      warnIfOverlapping('MOVE_ITEMS_WITH_TRACKS')
    },
  })
}
