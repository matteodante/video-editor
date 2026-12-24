import { useMemo } from 'react'
import type { ShapeItem, TimelineItem } from '@/types/timeline'
import { useKeyframesStore } from '@/features/editor/deps/timeline-store'
import { hasPathVertexKeyframes, resolveAnimatedShapeItem } from '@/features/editor/deps/keyframes'
import {
  getShapeSectionControlVisibility,
  type ShapeSectionControlVisibility,
} from './shape-section-visibility'
import { getSharedShapeValues, type ShapeSharedValues } from './shape-section-shared-values'
import { useShownItems } from './use-shown-items'

export interface ShapeSectionSelectionParams {
  items: TimelineItem[]
  isEditing: boolean
  editingItemId: string | null
  penMode: boolean
}

export interface ShapeSectionSelection {
  shapeItems: ShapeItem[]
  itemIds: string[]
  sharedValues: ShapeSharedValues | null
  singlePathShape: ShapeItem | null
  pathTopologyLocked: boolean
  isEditingPathShape: boolean
  controlVisibility: ShapeSectionControlVisibility
}

export function useShapeSectionSelection({
  items,
  isEditing,
  editingItemId,
  penMode,
}: ShapeSectionSelectionParams): ShapeSectionSelection {
  const shapeItems = useMemo(
    () => items.filter((item): item is ShapeItem => item.type === 'shape'),
    [items],
  )

  const itemIds = useMemo(() => shapeItems.map((item) => item.id), [shapeItems])

  const shownItems = useShownItems(shapeItems, itemIds, resolveAnimatedShapeItem)
  const sharedValues = useMemo(() => getSharedShapeValues(shownItems), [shownItems])

  const singlePathShape =
    shapeItems.length === 1 && shapeItems[0]?.shapeType === 'path' ? shapeItems[0] : null
  const singlePathKeyframes = useKeyframesStore((state) =>
    singlePathShape ? state.keyframesByItemId[singlePathShape.id] : undefined,
  )
  const pathTopologyLocked = hasPathVertexKeyframes(singlePathKeyframes)
  const isEditingPathShape =
    !!singlePathShape && isEditing && !penMode && editingItemId === singlePathShape.id
  const controlVisibility = getShapeSectionControlVisibility(shapeItems)
  return {
    shapeItems,
    itemIds,
    sharedValues,
    singlePathShape,
    pathTopologyLocked,
    isEditingPathShape,
    controlVisibility,
  }
}
