import type { SelectionState } from '@/shared/state/selection/types'
import type { TimelineItem } from '@/types/timeline'
import { expandSelectionWithLinkedItems } from '../../utils/linked-items'

export function shouldSuppressTimelineItemClickAfterDrag(
  activeTool: SelectionState['activeTool'],
  dragWasActive: boolean,
  isDragCurrentlyActive = false,
): boolean {
  if (!dragWasActive && !isDragCurrentlyActive) {
    return false
  }

  return activeTool === 'select' || activeTool === 'trim-edit'
}

export function isTimelineMultiSelectModifier(event: {
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
}): boolean {
  return event.ctrlKey || event.metaKey || event.shiftKey
}

export function resolveTimelineItemClickSelection(params: {
  selectedItemIds: readonly string[]
  targetIds: readonly string[]
  items: TimelineItem[]
  linkedSelectionEnabled: boolean
  isMultiSelect: boolean
}): string[] {
  const { selectedItemIds, targetIds, items, linkedSelectionEnabled, isMultiSelect } = params
  if (!isMultiSelect) {
    return [...targetIds]
  }

  const isTargetAlreadySelected = targetIds.some((id) => selectedItemIds.includes(id))
  if (isTargetAlreadySelected) {
    const targetIdSet = new Set(targetIds)
    return selectedItemIds.filter((id) => !targetIdSet.has(id))
  }

  return linkedSelectionEnabled
    ? expandSelectionWithLinkedItems(items, [...selectedItemIds, ...targetIds])
    : Array.from(new Set([...selectedItemIds, ...targetIds]))
}
