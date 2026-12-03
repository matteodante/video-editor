/**
 * Track Actions - Operations on timeline tracks.
 */

import type { TimelineTrack } from '@/types/timeline'
import { useSelectionStore } from '@/shared/state/selection'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useTransitionsStore } from '../transitions-store'
import { execute } from './shared'

export function setTracks(tracks: TimelineTrack[]): void {
  execute(
    'SET_TRACKS',
    () => {
      const itemsStore = useItemsStore.getState()
      itemsStore.setTracks(tracks)

      // Remove items, keyframes, transitions, and selections left on deleted tracks so the document stays consistent.
      const survivingTrackIds = new Set(useItemsStore.getState().tracks.map((track) => track.id))
      const orphanedIds = useItemsStore
        .getState()
        .items.filter((item) => !survivingTrackIds.has(item.trackId))
        .map((item) => item.id)

      if (orphanedIds.length > 0) {
        useItemsStore.getState()._removeItems(orphanedIds)
        useTransitionsStore.getState()._removeTransitionsForItems(orphanedIds)
        useKeyframesStore.getState()._removeKeyframesForItems(orphanedIds)

        const orphanedSet = new Set(orphanedIds)
        const selection = useSelectionStore.getState()
        const nextSelectedIds = selection.selectedItemIds.filter((id) => !orphanedSet.has(id))
        if (nextSelectedIds.length !== selection.selectedItemIds.length) {
          selection.selectItems(nextSelectedIds)
        }
      }

      useTimelineSettingsStore.getState().markDirty()
    },
    { count: tracks.length },
  )
}
