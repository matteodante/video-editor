import type { TimelineTrack } from '@/types/timeline'
import { pruneEmptyLayerGroups } from '../../utils/group-utils'
import { reconcileTimelineSelection } from '../session-projection'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useTransitionsStore } from '../transitions-store'
import { serializeTracksForSession, submitTyped } from './shared'

/** Changes the same fields of several tracks in one undo step. */
export function updateTracks(
  trackIds: ReadonlySet<string>,
  updates: Partial<TimelineTrack>,
): void {
  setTracks(
    useItemsStore
      .getState()
      .tracks.map((track) => (trackIds.has(track.id) ? { ...track, ...updates } : track)),
  )
}

export function setTracks(requested: TimelineTrack[]): void {
  const tracks = pruneEmptyLayerGroups(requested)
  const nextIds = new Set(tracks.map(track => track.id))
  const removingTracks = useItemsStore.getState().tracks.some(track => !nextIds.has(track.id))
  const compositionId = getActiveSessionCompositionId()
  submitTyped(
    'SET_TRACKS',
    {
      op: 'setTracks',
      composition_id: compositionId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: removingTracks,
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
        }
        reconcileTimelineSelection()
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}
