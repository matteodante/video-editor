import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { notifyRefusedChange } from '../../session-refusal'
import { reportSessionTransitionBreakages } from '../shared'
import { canJoinMultipleItems, groupJoinSelection } from '../../../utils/clip-utils'
import {
  getEditLockedTrackIds,
  getMatchingSynchronizedLinkedCounterpart,
  getSynchronizedLinkedItems,
} from '../../../utils/linked-items'
import { isLinkedSelectionEnabled, requestPostEditWarmForItems } from './shared'

export async function joinItems(itemIds: string[]): Promise<void> {
  const { items, tracks } = useItemsStore.getState()
  const ids = new Set(itemIds)
  const lockedTrackIds = getEditLockedTrackIds(tracks)
  const selected = groupJoinSelection(items.filter((item) => ids.has(item.id)), lockedTrackIds)
  const primary = selected[0]
  if (!primary) return
  const groups = selected.map((group) => group.map((item) => item.id))
  if (isLinkedSelectionEnabled()) {
    const included = new Set(selected.map((group) => group[0]!.trackId))
    for (const partner of getSynchronizedLinkedItems(items, primary[0]!.id)) {
      if (included.has(partner.trackId) || lockedTrackIds.includes(partner.trackId)) continue
      const matches = primary.map((item) =>
        getMatchingSynchronizedLinkedCounterpart(items, item.id, partner.trackId, partner.type),
      )
      if (matches.every((item) => item !== null) && canJoinMultipleItems(matches)) {
        groups.push(matches.map((item) => item.id))
        included.add(partner.trackId)
      }
    }
  }

  const transitionsBefore = useTransitionsStore.getState().transitions
  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'joinItems',
        composition_id: getActiveSessionCompositionId(),
        groups,
        locked_track_ids: lockedTrackIds,
      },
      { type: 'JOIN_ITEMS', payload: { itemIds } },
    )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    notifyRefusedChange(error)
  }
}
