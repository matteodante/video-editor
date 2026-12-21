import type { TimelineItem, TimelineTrack } from '@/types/timeline'

export function getVisibleTrackIds(tracks: TimelineTrack[]): Set<string> {
  return new Set(
    resolveEffectiveTrackStates(tracks)
      .filter((track) => track.visible !== false)
      .map((track) => track.id),
  )
}

export function pruneEmptyLayerGroups(tracks: TimelineTrack[]): TimelineTrack[] {
  const populatedGroupIds = new Set(
    tracks
      .filter((track) => !track.isGroup && track.parentTrackId)
      .map((track) => track.parentTrackId as string),
  )

  const nextTracks = tracks.filter((track) => !track.isGroup || populatedGroupIds.has(track.id))
  return nextTracks.length === tracks.length ? tracks : nextTracks
}

export function pruneEmptyLayerGroupHierarchy(
  tracks: TimelineTrack[],
  items: ReadonlyArray<Pick<TimelineItem, 'trackId'>>,
): TimelineTrack[] {
  const populatedTrackIds = new Set(items.map((item) => item.trackId))
  for (const track of resolveEffectiveTrackStates(tracks)) {
    if (track.locked) populatedTrackIds.add(track.id)
  }
  const tracksWithPopulatedGroupChildren = tracks.filter(
    (track) => track.isGroup || !track.parentTrackId || populatedTrackIds.has(track.id),
  )

  return pruneEmptyLayerGroups(tracksWithPopulatedGroupChildren)
}

export function resolveEffectiveTrackStates(tracks: TimelineTrack[]): TimelineTrack[] {
  const groupsById = new Map(
    tracks.filter((track) => track.isGroup).map((track) => [track.id, track] as const),
  )

  return tracks
    .filter((track) => !track.isGroup)
    .map((track) => {
      const parentGroup = track.parentTrackId ? groupsById.get(track.parentTrackId) : undefined
      if (!parentGroup) {
        return track
      }

      return {
        ...track,
        locked: track.locked || parentGroup.locked,
        muted: track.muted || parentGroup.muted,
        visible: track.visible !== false && parentGroup.visible !== false,
        solo: track.solo || parentGroup.solo,
      }
    })
}
