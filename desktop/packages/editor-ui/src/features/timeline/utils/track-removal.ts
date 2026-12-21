import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { resolveEffectiveTrackStates } from './group-utils'

export function getRemovableTrackIds(tracks: TimelineTrack[], requested: string[]): string[] {
  const wanted = new Set(requested)
  const layers = resolveEffectiveTrackStates(tracks)
  const ids = layers.filter(t => wanted.has(t.id) && !t.locked).map(t => t.id)
  return ids.length === layers.length ? [] : ids
}

export function getEmptyTrackIdsForRemoval(
  tracks: TimelineTrack[],
  itemsByTrackId: Record<string, TimelineItem[]>,
  contextTrackId: string,
): string[] {
  const layers = resolveEffectiveTrackStates(tracks)
  const emptyTrackIds = layers
    .filter((track) => !track.locked && !itemsByTrackId[track.id]?.length)
    .map((track) => track.id)

  if (emptyTrackIds.length >= layers.length) {
    const keep = emptyTrackIds.includes(contextTrackId) ? contextTrackId : emptyTrackIds[0]
    return emptyTrackIds.filter((trackId) => trackId !== keep)
  }

  return emptyTrackIds
}
