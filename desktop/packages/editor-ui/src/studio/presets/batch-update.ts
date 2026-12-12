import { useItemsStore } from '@/features/timeline/stores/items-store'
import { getActiveSessionCompositionId } from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { serializeItemsForSession, submitTyped } from '@/features/timeline/stores/actions/shared'
import type { TimelineItem } from '@/types/timeline'

export interface ClipUpdate {
  readonly id: string
  readonly updates: Partial<TimelineItem>
}

export function updateClipsTogether(type: string, changes: readonly ClipUpdate[]): void {
  const targets = changes.filter(
    (change) => useItemsStore.getState().itemById[change.id] !== undefined,
  )
  if (targets.length === 0) return
  for (const { id, updates } of targets) {
    useItemsStore.getState()._updateItem(id, updates)
  }
  const latestById = useItemsStore.getState().itemById
  const uniqueIds = Array.from(new Set(targets.map((c) => c.id)))
  const updatedItems = uniqueIds
    .map((id) => latestById[id])
    .filter((item): item is TimelineItem => item !== undefined)
  if (updatedItems.length === 0) return
  submitTyped(
    type,
    {
      op: 'upsertItems',
      composition_id: getActiveSessionCompositionId(),
      items_json: serializeItemsForSession(updatedItems),
      repair_transitions: false,
    },
    {
      payload: { ids: uniqueIds, count: uniqueIds.length },
      optimisticApply: () => {
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}
