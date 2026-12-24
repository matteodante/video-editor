import type { TimelineItem, TimelineTrack } from '@/types/timeline'

/** The locked tracks, and locked groups around them, that keep these clips from being changed. */
export function getClipLocks(
  items: readonly TimelineItem[],
  tracks: readonly TimelineTrack[],
): TimelineTrack[] {
  const trackById = new Map(tracks.map((track) => [track.id, track]))
  const locks = new Set<TimelineTrack>()
  for (const item of items) {
    const track = trackById.get(item.trackId)
    const group = track?.parentTrackId ? trackById.get(track.parentTrackId) : undefined
    for (const holder of [track, group]) if (holder?.locked) locks.add(holder)
  }
  return [...locks]
}
