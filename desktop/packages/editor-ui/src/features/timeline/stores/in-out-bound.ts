import type { TimelineItem } from '@/types/timeline'
import { getActiveCompositionId } from './composition-navigation-active'
import { useCompositionsStore } from './compositions-store'
import { useItemsStore } from './items-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { getCompositionMaxFrame, getEffectiveTimelineMaxFrame } from '../utils/in-out-points'

export function getActiveInOutMaxFrame(items?: TimelineItem[], fps?: number): number {
  const activeCompositionId = getActiveCompositionId()

  if (activeCompositionId !== null) {
    const composition = useCompositionsStore.getState().getComposition(activeCompositionId)
    if (composition) {
      return getCompositionMaxFrame(composition.durationInFrames)
    }
  }

  return getEffectiveTimelineMaxFrame(
    items ?? useItemsStore.getState().items,
    fps ?? useTimelineSettingsStore.getState().fps,
  )
}
