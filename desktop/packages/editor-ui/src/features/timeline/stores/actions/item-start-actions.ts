import { useItemsStore } from '../items-store'
import { findNearestAvailableGroupShift } from '../../utils/collision-utils'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import {
  expandItemIdsWithAttachedCaptions,
  expandSelectionWithLinkedItems,
  filterUnlockedItemIds,
} from '../../utils/linked-items'
import { isLinkedSelectionEnabled } from './edit/shared'
import { moveItems } from './item-move-delete-actions'

/**
 * Puts a clip at `from` on its track by the rules of a drag: its linked clips and captions go with
 * it, and where another clip is in the way it stops at the nearest free place.
 */
export function moveItemStart(
  id: string,
  from: number,
  { forceLinked = false }: { forceLinked?: boolean } = {},
): void {
  const { items, tracks, itemById } = useItemsStore.getState()
  const anchor = itemById[id]
  if (!anchor || !Number.isFinite(from)) return
  const linkedIds =
    forceLinked || isLinkedSelectionEnabled() ? expandSelectionWithLinkedItems(items, [id]) : [id]
  const movedIds = new Set(
    filterUnlockedItemIds(
      items,
      resolveEffectiveTrackStates(tracks),
      expandItemIdsWithAttachedCaptions(items, linkedIds),
    ),
  )
  if (!movedIds.has(id)) return

  const delta = Math.round(from) - anchor.from
  const moved = items
    .filter((item) => movedIds.has(item.id))
    .map((item) => ({
      id: item.id,
      proposedFrom: item.from + delta,
      durationInFrames: item.durationInFrames,
      trackId: item.trackId,
    }))
  const shift = findNearestAvailableGroupShift(
    moved,
    items.filter((item) => !movedIds.has(item.id)),
  )
  if (shift === null || delta + shift === 0) return
  moveItems(moved.map((item) => ({ id: item.id, from: item.proposedFrom + shift })))
}
