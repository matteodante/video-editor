import { useItemsStore } from '@/features/timeline/stores/items-store'
import { getActiveSessionCompositionId } from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import {
  serializeItemPatchesForSession,
  submitTyped,
  type ItemPatchEntry,
} from '@/features/timeline/stores/actions/shared'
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
  const mergedPatches = new Map<string, Record<string, unknown>>()
  for (const { id, updates } of targets) {
    useItemsStore.getState()._updateItem(id, updates)
    const prev = mergedPatches.get(id) ?? {}
    mergedPatches.set(id, { ...prev, ...updates })
  }
  const latestById = useItemsStore.getState().itemById
  const uniqueIds = Array.from(mergedPatches.keys()).filter((id) => latestById[id] !== undefined)
  if (uniqueIds.length === 0) return
  const patches: ItemPatchEntry[] = uniqueIds.map((id) => ({
    id,
    ...mergedPatches.get(id),
  }))
  submitTyped(
    type,
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(patches),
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
