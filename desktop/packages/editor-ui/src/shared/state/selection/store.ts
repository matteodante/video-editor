import { create } from 'zustand'
import type { SelectionState, SelectionActions, SelectionDragState } from './types'

function areStringListsEqual(previous: readonly string[], next: readonly string[]): boolean {
  if (previous.length !== next.length) {
    return false
  }

  for (let index = 0; index < previous.length; index += 1) {
    if (previous[index] !== next[index]) {
      return false
    }
  }

  return true
}

function normalizeDragState(dragState: SelectionDragState): SelectionDragState {
  if (!dragState) {
    return null
  }

  return {
    ...dragState,
    draggedItemIdSet: dragState.draggedItemIdSet ?? new Set(dragState.draggedItemIds),
    draggedTrackIdSet: dragState.draggedTrackIdSet ?? new Set(dragState.draggedTrackIds ?? []),
  }
}

export const useSelectionStore = create<SelectionState & SelectionActions>((set) => ({
  selectedItemIds: [],
  selectedItemIdSet: new Set<string>(),
  selectedMarkerId: null,
  markerSelectionRevision: 0,
  selectedTransitionId: null,
  selectedTrackId: null,
  selectedTrackIds: [],
  activeTrackId: null,
  selectedSceneObject: null,
  selectionType: null,
  activeTool: 'select',
  activeSnapTarget: null,
  activeLinkedDropTarget: null,
  dragState: null,
  editKeyframePanelOpen: false,
  expandedKeyframeLanes: new Set<string>(),

  selectItems: (ids) =>
    set((state) => {
      const nextSelectionType =
        ids.length > 0 ? 'item' : state.selectedTrackIds.length > 0 ? 'track' : null
      if (
        areStringListsEqual(state.selectedItemIds, ids) &&
        state.selectedMarkerId === null &&
        state.selectedTransitionId === null &&
        state.selectedSceneObject === null &&
        state.selectionType === nextSelectionType
      ) {
        return state
      }

      return {
        selectedItemIds: ids,
        selectedItemIdSet: new Set(ids),
        expandedKeyframeLanes: state.editKeyframePanelOpen
          ? ids.length === 1
            ? new Set([ids[0]!])
            : new Set<string>()
          : state.expandedKeyframeLanes,
        selectedMarkerId: null,
        selectedTransitionId: null,
        selectedSceneObject: null,
        selectionType: nextSelectionType,
      }
    }),
  selectMarker: (id) =>
    set((state) => ({
      selectedMarkerId: id,
      markerSelectionRevision: id !== null ? state.markerSelectionRevision + 1 : state.markerSelectionRevision,
      selectedTransitionId: null,
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedSceneObject: null,
      selectionType: id ? 'marker' : null,
    })),
  selectSceneObject: (selectedSceneObject) =>
    set({
      selectedSceneObject,
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedMarkerId: null,
      selectedTransitionId: null,
      selectedTrackId: null,
      selectedTrackIds: [],
      selectionType: null,
    }),
  selectTransition: (id) =>
    set({
      selectedTransitionId: id,
      selectedMarkerId: null,
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedSceneObject: null,
      selectionType: id ? 'transition' : null,
    }),
  selectTrack: (id) =>
    set({
      selectedTransitionId: null,
      selectedTrackId: id,
      activeTrackId: id,
      selectedTrackIds: id ? [id] : [],
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedMarkerId: null,
      selectedSceneObject: null,
      selectionType: id ? 'track' : null,
    }),
  selectTracks: (ids, append = false) =>
    set((state) => {
      const newSelectedIds = append ? Array.from(new Set([...state.selectedTrackIds, ...ids])) : ids
      return {
        selectedTransitionId: null,
        selectedTrackIds: newSelectedIds,
        activeTrackId: ids[0] ?? newSelectedIds[0] ?? null,
        selectedTrackId: ids[0] ?? newSelectedIds[0] ?? null,
        selectedItemIds: [],
        selectedItemIdSet: new Set<string>(),
        expandedKeyframeLanes: new Set<string>(),
        selectedMarkerId: null,
        selectedSceneObject: null,
        selectionType: newSelectedIds.length > 0 ? 'track' : null,
      }
    }),
  setActiveTrack: (id) =>
    set({
      selectedTransitionId: null,
      activeTrackId: id,
      selectedTrackId: id,
      selectedTrackIds: id ? [id] : [],
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedMarkerId: null,
      selectedSceneObject: null,
      selectionType: id ? 'track' : null,
    }),
  toggleTrackSelection: (id) =>
    set((state) => {
      const isSelected = state.selectedTrackIds.includes(id)
      const newSelectedIds = isSelected
        ? state.selectedTrackIds.filter((trackId) => trackId !== id)
        : [...state.selectedTrackIds, id]

      return {
        selectedTransitionId: null,
        selectedTrackIds: newSelectedIds,
        activeTrackId: newSelectedIds[0] || null,
        selectedTrackId: newSelectedIds[0] || null,
        selectedItemIds: [],
        selectedItemIdSet: new Set<string>(),
        expandedKeyframeLanes: new Set<string>(),
        selectedMarkerId: null,
        selectedSceneObject: null,
        selectionType: newSelectedIds.length > 0 ? 'track' : null,
      }
    }),
  clearSelection: () =>
    set({
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedMarkerId: null,
      selectedTransitionId: null,
      selectedTrackId: null,
      selectedTrackIds: [],
      activeTrackId: null,
      selectedSceneObject: null,
      selectionType: null,
    }),
  clearItemSelection: () =>
    set((state) => ({
      selectedItemIds: [],
      selectedItemIdSet: new Set<string>(),
      expandedKeyframeLanes: new Set<string>(),
      selectedSceneObject: null,
      selectionType: state.selectedTrackIds.length > 0 ? 'track' : null,
    })),
  setDragState: (dragState) =>
    set((state) => ({
      dragState: normalizeDragState(dragState),
      activeSnapTarget: dragState ? state.activeSnapTarget : null,
      activeLinkedDropTarget: dragState ? state.activeLinkedDropTarget : null,
    })),
  setActiveSnapTarget: (activeSnapTarget) => set({ activeSnapTarget }),
  setActiveLinkedDropTarget: (activeLinkedDropTarget) => set({ activeLinkedDropTarget }),
  setActiveTool: (tool) => set({ activeTool: tool }),
  toggleEditKeyframePanel: () =>
    set((state) => {
      const open = !state.editKeyframePanelOpen
      const selectedItemId = state.selectedItemIds.length === 1 ? state.selectedItemIds[0] : null
      return {
        editKeyframePanelOpen: open,
        expandedKeyframeLanes:
          open && selectedItemId ? new Set([selectedItemId]) : new Set<string>(),
      }
    }),
  setEditKeyframePanelOpen: (open) =>
    set((state) => {
      if (state.editKeyframePanelOpen === open) return state
      const selectedItemId = state.selectedItemIds.length === 1 ? state.selectedItemIds[0] : null
      return {
        editKeyframePanelOpen: open,
        expandedKeyframeLanes:
          open && selectedItemId ? new Set([selectedItemId]) : new Set<string>(),
      }
    }),
  toggleKeyframeLanes: (itemId) =>
    set((state) => {
      const isOpen = state.editKeyframePanelOpen && state.expandedKeyframeLanes.has(itemId)
      return {
        selectedItemIds: [itemId],
        selectedItemIdSet: new Set([itemId]),
        selectedMarkerId: null,
        selectedTransitionId: null,
        selectedSceneObject: null,
        selectionType: 'item',
        editKeyframePanelOpen: !isOpen,
        expandedKeyframeLanes: isOpen ? new Set<string>() : new Set([itemId]),
      }
    }),
  setKeyframeLanesExpanded: (itemId, expanded) =>
    set((state) => {
      if (expanded) {
        return { editKeyframePanelOpen: true, expandedKeyframeLanes: new Set([itemId]) }
      }
      if (!state.expandedKeyframeLanes.has(itemId)) return state
      return { editKeyframePanelOpen: false, expandedKeyframeLanes: new Set<string>() }
    }),
}))
