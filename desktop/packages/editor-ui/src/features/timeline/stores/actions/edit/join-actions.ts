import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { notifyRefusedChange } from '../../session-refusal'
import { reportSessionTransitionBreakages } from '../shared'
import { getSynchronizedLinkedCounterpartPairForEdit } from '../linked-edit'
import { isLinkedSelectionEnabled, requestPostEditWarmForItems } from './shared'

export async function joinItems(itemIds: string[]): Promise<void> {
  const { items, tracks } = useItemsStore.getState()
  const itemsToJoin = items
    .filter((item) => itemIds.includes(item.id))
    .toSorted((left, right) => left.from - right.from)
  if (itemsToJoin.length < 2) return

  const first = itemsToJoin[0]!
  if (!itemsToJoin.every((item) => item.type === first.type && item.trackId === first.trackId)) {
    return
  }

  const groups: string[][] = [itemsToJoin.map((item) => item.id)]
  if (itemsToJoin.length === 2) {
    const [leftItem, rightItem] = itemsToJoin
    if (leftItem && rightItem) {
      const counterpartPair = getSynchronizedLinkedCounterpartPairForEdit(
        items,
        leftItem.id,
        rightItem.id,
        isLinkedSelectionEnabled(),
      )
      if (counterpartPair) {
        const pair = [counterpartPair.leftCounterpart, counterpartPair.rightCounterpart].toSorted(
          (a, b) => a.from - b.from,
        )
        if (pair[0]!.type === pair[1]!.type && pair[0]!.trackId === pair[1]!.trackId) {
          groups.push(pair.map((item) => item.id))
        }
      }
    }
  }

  const lockedTrackIds = tracks.filter((track) => track.locked).map((track) => track.id)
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
