import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { execute } from '@/features/timeline/stores/actions/shared'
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
  execute(
    type,
    () => {
      for (const { id, updates } of targets) {
        useItemsStore.getState()._updateItem(id, updates)
      }
      useTimelineSettingsStore.getState().markDirty()
    },
    { ids: targets.map((change) => change.id), count: targets.length },
  )
}
