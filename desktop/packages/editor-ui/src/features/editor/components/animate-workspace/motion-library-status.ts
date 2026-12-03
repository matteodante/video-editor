import type { TimelineItem } from '@/types/timeline'

export function hasActiveMotionFilters(deferredSearchQuery: string, compatibleOnly: boolean): boolean {
  return deferredSearchQuery.trim().length > 0 || compatibleOnly
}

export function hasVisibleMotionResults(
  visiblePresetCount: number,
  visibleModulatorCount: number,
  visibleSavedPresetCount: number,
  selectedTextItemCount: number,
): boolean {
  return (
    visiblePresetCount > 0 ||
    visibleModulatorCount > 0 ||
    visibleSavedPresetCount > 0 ||
    selectedTextItemCount > 0
  )
}

export function isMotionClipSelection(
  selectedItemCount: number,
  selectedItemKind: TimelineItem['type'] | undefined,
  compositionEditorKind: string | undefined,
): boolean {
  return (
    selectedItemCount === 1 &&
    selectedItemKind === 'composition' &&
    compositionEditorKind === 'composite-2d'
  )
}
