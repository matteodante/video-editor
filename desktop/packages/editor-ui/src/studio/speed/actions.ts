import type { SpeedKeyCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTransitionsStore } from '@/features/timeline/stores/transitions-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import {
  getActiveSessionCompositionId,
  useSessionStore,
} from '@/features/timeline/stores/session-store'
import { notifyRefusedChange } from '@/features/timeline/stores/session-refusal'
import { reportSessionTransitionBreakages } from '@/features/timeline/stores/actions/shared'
import { getSynchronizedLinkedItemsForEdit } from '@/features/timeline/stores/actions/linked-edit'
import {
  isLinkedSelectionEnabled,
  requestPostEditWarmForItems,
} from '@/features/timeline/stores/actions/edit/shared'
import type { SpeedCurve } from './curve'

export function canHoldSpeedCurve(item: TimelineItem): boolean {
  if (item.type !== 'video') return false
  return item.isReversed !== true
}

export function toSpeedKeyCommands(curve: SpeedCurve): SpeedKeyCommand[] {
  return curve.keys.map((key) => ({
    frame: Math.round(key.frame),
    speed: Math.round(key.speed * 100) / 100,
    ...(key.ease !== undefined ? { ease: key.ease } : {}),
    ...(key.easeSlice !== undefined ? { easeSlice: key.easeSlice } : {}),
  }))
}

export async function setSpeedCurve(
  itemId: string,
  curve: SpeedCurve | null,
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const { items, tracks, itemById } = useItemsStore.getState()
  const item = itemById[itemId]
  if (item === undefined || !canHoldSpeedCurve(item)) return

  const synchronized = getSynchronizedLinkedItemsForEdit(
    items,
    itemId,
    isLinkedSelectionEnabled(),
  )
  const linkedIds = synchronized
    .filter((candidate) => candidate.id !== itemId)
    .map((candidate) => candidate.id)
  const lockedTrackIds = tracks.filter((track) => track.locked).map((track) => track.id)
  const transitionsBefore = useTransitionsStore.getState().transitions

  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'setSpeedCurve',
        composition_id: getActiveSessionCompositionId(),
        item_id: itemId,
        keys: curve === null ? null : toSpeedKeyCommands(curve),
        linked_item_ids: linkedIds,
        locked_track_ids: lockedTrackIds,
      },
      { type: 'SET_SPEED_CURVE', payload: { id: itemId } },
    )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export const applySpeedCurve = setSpeedCurve
