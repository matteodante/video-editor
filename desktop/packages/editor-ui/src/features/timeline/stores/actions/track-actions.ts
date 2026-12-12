import type { TimelineTrack } from '@/types/timeline'
import { useSelectionStore } from '@/shared/state/selection'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useTransitionsStore } from '../transitions-store'
import { serializeTracksForSession, submitTyped } from './shared'

export function setTracks(tracks: TimelineTrack[]): void {
  const compositionId = getActiveSessionCompositionId()
  submitTyped(
    'SET_TRACKS',
    {
      op: 'setTracks',
      composition_id: compositionId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: true,
    },
    {
      payload: { count: tracks.length },
      optimisticApply: () => {
        const itemsStore = useItemsStore.getState()
        itemsStore.setTracks(tracks)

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
    },
  )
}
