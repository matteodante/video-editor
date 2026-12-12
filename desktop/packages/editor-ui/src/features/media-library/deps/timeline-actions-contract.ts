import { registerMediaRelinkingTimelineActions } from '../stores/media-relinking-timeline-actions'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTransitionsStore } from '@/features/timeline/stores/transitions-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { getSynchronizedLinkedItems } from '@/features/timeline/utils/linked-items'
import {
  addItems,
  commitTimelineItems,
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  getMediaDeletionImpact,
  openComposition,
  openCompositionAsTab,
  removeItems,
  removeProjectItems,
  renameCompoundClip,
  setTracks,
  updateItem,
  updateProjectItem,
} from '@/features/timeline/stores/actions'
import { getActiveSessionCompositionId } from '@/features/timeline/stores/session-store'
import { submitTyped } from '@/features/timeline/stores/actions/shared'

const unregisterMediaRelinkingTimelineActions = registerMediaRelinkingTimelineActions({
  removeProjectItems,
  updateProjectItem,
  getItemsState: () => {
    const { items, itemById } = useItemsStore.getState()
    return { items, itemById }
  },
  getFps: () => useTimelineSettingsStore.getState().fps,
  getSynchronizedLinkedItems,
})

if (import.meta.hot) {
  import.meta.hot.dispose(unregisterMediaRelinkingTimelineActions)
}

function removeTimelineItemsExact(ids: string[]): void {
  const existingIds = ids.filter((id) => useItemsStore.getState().itemById[id] !== undefined)
  if (existingIds.length === 0) return

  submitTyped(
    'REMOVE_ITEMS',
    {
      op: 'removeItems',
      composition_id: getActiveSessionCompositionId(),
      item_ids: existingIds,
      repair_transitions: false,
    },
    {
      payload: { ids: existingIds, exact: true },
      optimisticApply: () => {
        useItemsStore.getState()._removeItems(existingIds)
        useTransitionsStore.getState()._removeTransitionsForItems(existingIds)
        useKeyframesStore.getState()._removeKeyframesForItems(existingIds)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export {
  addItems,
  commitTimelineItems,
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  getMediaDeletionImpact,
  openComposition,
  openCompositionAsTab,
  removeTimelineItemsExact,
  removeItems,
  removeProjectItems,
  renameCompoundClip,
  setTracks,
  updateItem,
  useItemsStore,
  useTimelineSettingsStore,
}
