import { useMemo } from 'react'
import { useThrottledFrame } from '@/features/editor/deps/preview'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { useKeyframesByItemId } from './use-keyframes-by-item-id'

/** The clips with their animated values as they are under the playhead. Keep `resolve` stable. */
export function useShownItems<T extends TimelineItem>(
  items: T[],
  itemIds: string[],
  resolve: (item: T, lanes: ItemKeyframes, relativeFrame: number) => T,
): T[] {
  const lanesById = useKeyframesByItemId(itemIds)
  const frame = useThrottledFrame()
  return useMemo(
    () =>
      items.map((item) => {
        const lanes = lanesById.get(item.id)
        return lanes ? resolve(item, lanes, frame - item.from) : item
      }),
    [frame, items, lanesById, resolve],
  )
}
