import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'

export function hasUnsavedProjectEdits(): boolean {
  return useTimelineSettingsStore.getState().isDirty
}
