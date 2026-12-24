import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { getTransformParentRejection } from '../compose-workspace/transform-parent-validation'

export interface TransformParentCandidate {
  item: TimelineItem
  /** Tells apart candidates with the same name: a layer number, or a track name. May be empty. */
  mark: string
}

/** The clips of the open timeline, from the top track down and then in time. */
export function getClipParentCandidates(
  items: readonly TimelineItem[],
  tracks: readonly TimelineTrack[],
): TransformParentCandidate[] {
  const trackById = new Map(tracks.map((track) => [track.id, track]))
  const orderOf = (item: TimelineItem) => trackById.get(item.trackId)?.order ?? tracks.length
  return items
    .toSorted((a, b) => orderOf(a) - orderOf(b) || a.from - b.from)
    .map((item) => {
      const trackName = trackById.get(item.trackId)?.name ?? ''
      // The tracks of a Motion composition have the name of their only layer.
      return { item, mark: trackName === item.label ? '' : trackName }
    })
}

/** The candidates every child can follow, with the parent they already have. */
export function filterTransformParentCandidates(
  candidates: readonly TransformParentCandidate[],
  childItemIds: readonly string[],
  itemById: Record<string, TimelineItem>,
  keyframesByItemId: Record<string, ItemKeyframes>,
): TransformParentCandidate[] {
  return candidates.filter(({ item }) =>
    childItemIds.every((childItemId) => {
      const rejection = getTransformParentRejection({
        childItemId,
        parentItemId: item.id,
        itemById,
        keyframesByItemId,
      })
      return rejection === null || rejection.reason === 'already-parented'
    }),
  )
}

/** The parent all the children share, `undefined` when they have none, `mixed` when they differ. */
export function getSharedTransformParentId(
  items: readonly TimelineItem[],
): string | undefined | 'mixed' {
  const parentItemId = items[0]?.transformParent?.parentItemId
  return items.every((item) => item.transformParent?.parentItemId === parentItemId)
    ? parentItemId
    : 'mixed'
}
