type SelectionSnapTarget = {
  frame: number
  type: 'grid' | 'item-start' | 'item-end' | 'marker' | 'playhead'
  itemId?: string
} | null

type SelectionLinkedDropTarget = {
  trackId: string
  zone: 'video' | 'audio'
  createNew?: boolean
} | null

export type SelectionDragState = {
  isDragging: boolean
  draggedItemIds: string[]
  draggedItemIdSet?: Set<string>
  draggedTrackIds?: string[]
  draggedTrackIdSet?: Set<string>
  offset: { x: number; y: number }
  isAltDrag?: boolean
} | null

/** A camera or a light of the open timeline, which has no clip to click. */
export interface SelectedSceneObject {
  readonly kind: 'camera' | 'light'
  readonly id: string
}

export interface SelectionState {
  selectedItemIds: string[]
  selectedItemIdSet: Set<string>
  selectedMarkerId: string | null
  markerSelectionRevision: number
  selectedTransitionId: string | null
  selectedTrackId: string | null
  selectedTrackIds: string[]
  activeTrackId: string | null
  /** Never set together with items, tracks, a marker or a transition. */
  selectedSceneObject: SelectedSceneObject | null
  selectionType: 'item' | 'track' | 'marker' | 'transition' | null
  activeTool: 'select' | 'trim-edit' | 'razor' | 'rate-stretch' | 'slip' | 'slide'
  activeSnapTarget: SelectionSnapTarget
  activeLinkedDropTarget: SelectionLinkedDropTarget
  dragState: SelectionDragState
  editKeyframePanelOpen: boolean
  expandedKeyframeLanes: Set<string>
}

export interface SelectionActions {
  selectItems: (ids: string[]) => void
  selectMarker: (id: string | null) => void
  selectTransition: (id: string | null) => void
  selectSceneObject: (object: SelectedSceneObject | null) => void
  selectTrack: (id: string | null) => void
  selectTracks: (ids: string[], append?: boolean) => void
  setActiveTrack: (id: string | null) => void
  toggleTrackSelection: (id: string) => void
  clearSelection: () => void
  clearItemSelection: () => void
  setDragState: (dragState: SelectionState['dragState']) => void
  setActiveSnapTarget: (target: SelectionSnapTarget) => void
  setActiveLinkedDropTarget: (target: SelectionLinkedDropTarget) => void
  setActiveTool: (tool: SelectionState['activeTool']) => void
  toggleEditKeyframePanel: () => void
  setEditKeyframePanelOpen: (open: boolean) => void
  toggleKeyframeLanes: (itemId: string) => void
  setKeyframeLanesExpanded: (itemId: string, expanded: boolean) => void
}
