import { useCallback, useMemo } from 'react'
import type { TimelineItem as TimelineItemType } from '@/types/timeline'
import { useItemsStore } from '../../stores/items-store'
import { getTrackItemRelations } from '../../stores/items-store-indexes'
import { canJoinItems } from '@/features/timeline/utils/clip-utils'

export interface ClipNeighbors {
  leftNeighbor: TimelineItemType | null
  rightNeighbor: TimelineItemType | null
  hasJoinableLeft: boolean
  hasJoinableRight: boolean
  hasGapBefore: boolean
  gapBeforeFrames: number
}

export function useClipNeighbors(item: TimelineItemType): ClipNeighbors {
  const neighborKey = useItemsStore(
    useCallback(
      (s) => getTrackItemRelations(s.itemsByTrackId[item.trackId], item).neighborKey,
      [item],
    ),
  )

  const getNeighbors = useCallback(() => {
    const trackItems = useItemsStore.getState().itemsByTrackId[item.trackId] ?? []
    const relations = getTrackItemRelations(trackItems, item)
    const left = relations.leftNeighbor
    const right = relations.rightNeighbor

    return {
      leftNeighbor: left,
      rightNeighbor: right,
      hasJoinableLeft: left ? canJoinItems(left, item) : false,
      hasJoinableRight: right ? canJoinItems(item, right) : false,
    }
  }, [item])

  const { leftNeighbor, rightNeighbor, hasJoinableLeft, hasJoinableRight } = useMemo(() => {
    void neighborKey
    return getNeighbors()
  }, [getNeighbors, neighborKey])

  const hasGapBefore = item.from > 0 && !leftNeighbor

  const gapBeforeFrames = useMemo(() => {
    if (!hasGapBefore) return 0
    const trackItems = useItemsStore.getState().itemsByTrackId[item.trackId] ?? []
    return getTrackItemRelations(trackItems, item).gapBeforeFrames
  }, [hasGapBefore, item])

  return {
    leftNeighbor,
    rightNeighbor,
    hasJoinableLeft,
    hasJoinableRight,
    hasGapBefore,
    gapBeforeFrames,
  }
}
