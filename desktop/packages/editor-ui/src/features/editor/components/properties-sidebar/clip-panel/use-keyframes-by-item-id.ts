import { useCallback, useMemo } from 'react'
import { useShallow } from 'zustand/react/shallow'
import { useKeyframesStore } from '@/features/editor/deps/timeline-store'
import type { ItemKeyframes } from '@/types/keyframe'

export function useKeyframesByItemId(itemIds: string[]): Map<string, ItemKeyframes | null> {
  const itemKeyframes = useKeyframesStore(
    useShallow(
      useCallback((s) => itemIds.map((itemId) => s.keyframesByItemId[itemId] ?? null), [itemIds]),
    ),
  )
  return useMemo(() => {
    const map = new Map<string, ItemKeyframes | null>()
    for (const [index, itemId] of itemIds.entries()) {
      map.set(itemId, itemKeyframes[index] ?? null)
    }
    return map
  }, [itemIds, itemKeyframes])
}
