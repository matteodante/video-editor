export interface DragState {
  itemId: string
  startFrame: number
  startTrackId: string
  startMouseX: number
  startMouseY: number
  currentMouseX: number
  currentMouseY: number
  draggedItems: Array<{
    id: string
    initialFrame: number
    initialTrackId: string
  }>
  isAltDrag?: boolean
}

export interface SnapTarget {
  frame: number
  type: 'grid' | 'item-start' | 'item-end' | 'marker' | 'playhead'
  itemId?: string
}

export interface UseTimelineDragReturn {
  isDragging: boolean
  dragOffset: { x: number; y: number }
  handleDragStart: (e: React.MouseEvent) => void
}
