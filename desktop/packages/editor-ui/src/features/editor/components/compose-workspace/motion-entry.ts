import type { TimelineItem } from '@/types/timeline'

interface MotionEntry {
  /** Compositions the Motion workspace can edit, in the order of the project. */
  motionIds: readonly string[]
  activeCompositionId: string | null
  items: readonly Pick<TimelineItem, 'id' | 'compositionId'>[]
  selectedItemIds: readonly string[]
  lastOpenedCompositionId: string | null
}

/** What Motion opens: the composition being edited, else the selected clip's, else the last one. */
export function motionCompositionToOpen(entry: MotionEntry): string | undefined {
  const selected = entry.items
    .filter((item) => entry.selectedItemIds.includes(item.id))
    .map((item) => item.compositionId)
  return (
    [entry.activeCompositionId, ...selected, entry.lastOpenedCompositionId].find(
      (id): id is string => typeof id === 'string' && entry.motionIds.includes(id),
    ) ?? entry.motionIds[0]
  )
}
