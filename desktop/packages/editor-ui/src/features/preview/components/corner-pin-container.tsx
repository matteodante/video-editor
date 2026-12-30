import { memo, useMemo, useEffect } from 'react'
import { useCornerPinStore } from '../stores/corner-pin-store'
import { useSelectionStore } from '@/shared/state/selection'
import { useItemsStore } from '@/features/preview/deps/timeline-store'
import { CornerPinOverlay } from './corner-pin-overlay'
import type { CoordinateParams } from '../types/gizmo'

interface CornerPinContainerProps {
  containerRect: DOMRect | null
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  zoom: number
}

export const CornerPinContainer = memo(function CornerPinContainer({
  containerRect,
  playerSize,
  projectSize,
  zoom,
}: CornerPinContainerProps) {
  const isEditing = useCornerPinStore((s) => s.isEditing)
  const editingItemId = useCornerPinStore((s) => s.editingItemId)
  const stopEditing = useCornerPinStore((s) => s.stopEditing)

  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const item = useItemsStore((s) => editingItemId ? s.itemById[editingItemId] : undefined)
  const active = isEditing && item && selectedItemIds.includes(item.id)

  useEffect(() => {
    if (isEditing && !active) stopEditing()
  }, [isEditing, active, stopEditing])

  const coordParams = useMemo((): CoordinateParams | null => {
    if (!containerRect) return null
    return { containerRect, playerSize, projectSize, zoom }
  }, [containerRect, playerSize, projectSize, zoom])

  if (!active || !coordParams) return null

  return <CornerPinOverlay key={item.id} coordParams={coordParams} item={item} />
})
