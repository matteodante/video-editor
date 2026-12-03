import { create } from 'zustand'
import type { MaskVertex } from '@/types/masks'

function normalizeVertexSelection(vertexIndices: number[]): number[] {
  return [...new Set(vertexIndices.filter((index) => Number.isInteger(index) && index >= 0))].sort(
    (a, b) => a - b,
  )
}

interface MaskEditorState {
  isEditing: boolean
  editingItemId: string | null
  selectedVertexIndices: number[]
  selectedVertexIndex: number | null
  draggingVertexIndex: number | null
  draggingHandle: 'in' | 'out' | null
  previewVertices: MaskVertex[] | null
  hoveredVertexIndex: number | null
  hoveredHandle: 'in' | 'out' | null

  penMode: boolean
  penVertices: MaskVertex[]
  penDraggingHandle: boolean
  penCursorPos: [number, number] | null

  shapePenMode: boolean
  finishPenRequestVersion: number
  cancelPenRequestVersion: number
  convertSelectedVertexRequestVersion: number
  convertSelectedVertexRequestMode: 'corner' | 'bezier' | null
}

interface MaskEditorActions {
  startEditing: (itemId: string) => void
  stopEditing: () => void
  selectVertices: (vertexIndices: number[], primaryIndex?: number | null) => void
  selectVertex: (vertexIndex: number | null) => void
  startVertexDrag: (vertexIndex: number) => void
  startHandleDrag: (vertexIndex: number, handle: 'in' | 'out') => void
  updatePreview: (vertices: MaskVertex[]) => void
  endDrag: () => void
  setHover: (vertexIndex: number | null, handle?: 'in' | 'out' | null) => void

  startPenMode: (itemId: string) => void
  cancelPenMode: () => void
  addPenVertex: (vertex: MaskVertex) => void
  setPenVertices: (vertices: MaskVertex[]) => void
  updatePenLastHandle: (outHandle: [number, number]) => void
  setPenDragging: (dragging: boolean) => void
  setPenCursorPos: (pos: [number, number] | null) => void
  getPenVertices: () => MaskVertex[]

  startShapePenMode: () => void
  requestFinishPenMode: () => void
  requestCancelPenMode: () => void
  requestConvertSelectedVertex: (mode: 'corner' | 'bezier') => void
}

export const useMaskEditorStore = create<MaskEditorState & MaskEditorActions>()((set, get) => ({
  isEditing: false,
  editingItemId: null,
  selectedVertexIndices: [],
  selectedVertexIndex: null,
  draggingVertexIndex: null,
  draggingHandle: null,
  previewVertices: null,
  hoveredVertexIndex: null,
  hoveredHandle: null,
  penMode: false,
  penVertices: [],
  penDraggingHandle: false,
  penCursorPos: null,
  shapePenMode: false,
  finishPenRequestVersion: 0,
  cancelPenRequestVersion: 0,
  convertSelectedVertexRequestVersion: 0,
  convertSelectedVertexRequestMode: null,

  startEditing: (itemId) =>
    set({
      isEditing: true,
      editingItemId: itemId,
      selectedVertexIndices: [],
      selectedVertexIndex: null,
      draggingVertexIndex: null,
      draggingHandle: null,
      previewVertices: null,
      hoveredVertexIndex: null,
      hoveredHandle: null,
      penMode: false,
      shapePenMode: false,
      penVertices: [],
      penDraggingHandle: false,
      penCursorPos: null,
      finishPenRequestVersion: 0,
      cancelPenRequestVersion: 0,
      convertSelectedVertexRequestVersion: 0,
      convertSelectedVertexRequestMode: null,
    }),

  stopEditing: () =>
    set({
      isEditing: false,
      editingItemId: null,
      selectedVertexIndices: [],
      selectedVertexIndex: null,
      draggingVertexIndex: null,
      draggingHandle: null,
      previewVertices: null,
      hoveredVertexIndex: null,
      hoveredHandle: null,
      penMode: false,
      shapePenMode: false,
      penVertices: [],
      penDraggingHandle: false,
      penCursorPos: null,
      finishPenRequestVersion: 0,
      cancelPenRequestVersion: 0,
      convertSelectedVertexRequestVersion: 0,
      convertSelectedVertexRequestMode: null,
    }),

  selectVertices: (vertexIndices, primaryIndex = null) =>
    set(() => {
      const selectedVertexIndices = normalizeVertexSelection(vertexIndices)
      const resolvedPrimaryIndex =
        selectedVertexIndices.length === 0
          ? null
          : primaryIndex !== null && selectedVertexIndices.includes(primaryIndex)
            ? primaryIndex
            : (selectedVertexIndices[selectedVertexIndices.length - 1] ?? null)
      return {
        selectedVertexIndices,
        selectedVertexIndex: resolvedPrimaryIndex,
      }
    }),

  selectVertex: (vertexIndex) =>
    set({
      selectedVertexIndices: vertexIndex === null ? [] : [vertexIndex],
      selectedVertexIndex: vertexIndex,
    }),

  startVertexDrag: (vertexIndex) =>
    set((state) => ({
      selectedVertexIndices: state.selectedVertexIndices.includes(vertexIndex)
        ? state.selectedVertexIndices
        : [vertexIndex],
      selectedVertexIndex: vertexIndex,
      draggingVertexIndex: vertexIndex,
      draggingHandle: null,
    })),

  startHandleDrag: (vertexIndex, handle) =>
    set((state) => ({
      selectedVertexIndices: state.selectedVertexIndices.includes(vertexIndex)
        ? state.selectedVertexIndices
        : [vertexIndex],
      selectedVertexIndex: vertexIndex,
      draggingVertexIndex: vertexIndex,
      draggingHandle: handle,
    })),

  updatePreview: (vertices) => set({ previewVertices: vertices }),

  endDrag: () =>
    set({
      draggingVertexIndex: null,
      draggingHandle: null,
      previewVertices: null,
    }),

  setHover: (vertexIndex, handle = null) =>
    set({ hoveredVertexIndex: vertexIndex, hoveredHandle: handle }),

  startPenMode: (itemId) =>
    set({
      isEditing: true,
      editingItemId: itemId,
      penMode: true,
      penVertices: [],
      penDraggingHandle: false,
      penCursorPos: null,
      selectedVertexIndices: [],
      selectedVertexIndex: null,
      draggingVertexIndex: null,
      draggingHandle: null,
      previewVertices: null,
      hoveredVertexIndex: null,
      hoveredHandle: null,
      finishPenRequestVersion: 0,
      cancelPenRequestVersion: 0,
      convertSelectedVertexRequestVersion: 0,
      convertSelectedVertexRequestMode: null,
    }),

  cancelPenMode: () =>
    set({
      penMode: false,
      shapePenMode: false,
      penVertices: [],
      penDraggingHandle: false,
      penCursorPos: null,
      isEditing: false,
      editingItemId: null,
      selectedVertexIndices: [],
      selectedVertexIndex: null,
      draggingVertexIndex: null,
      draggingHandle: null,
      previewVertices: null,
      hoveredVertexIndex: null,
      hoveredHandle: null,
      finishPenRequestVersion: 0,
      cancelPenRequestVersion: 0,
      convertSelectedVertexRequestVersion: 0,
      convertSelectedVertexRequestMode: null,
    }),

  addPenVertex: (vertex) =>
    set((state) => ({
      penVertices: [...state.penVertices, vertex],
    })),

  setPenVertices: (vertices) => set({ penVertices: vertices }),

  updatePenLastHandle: (outHandle) =>
    set((state) => {
      const verts = [...state.penVertices]
      const last = verts[verts.length - 1]
      if (!last) return state
      verts[verts.length - 1] = {
        ...last,
        outHandle,
        inHandle: [-outHandle[0], -outHandle[1]],
        tangentMode: 'smooth',
      }
      return { penVertices: verts }
    }),

  setPenDragging: (dragging) => set({ penDraggingHandle: dragging }),

  setPenCursorPos: (pos) => set({ penCursorPos: pos }),

  getPenVertices: () => get().penVertices,

  startShapePenMode: () =>
    set({
      isEditing: true,
      editingItemId: null,
      penMode: true,
      shapePenMode: true,
      penVertices: [],
      penDraggingHandle: false,
      penCursorPos: null,
      selectedVertexIndices: [],
      selectedVertexIndex: null,
      draggingVertexIndex: null,
      draggingHandle: null,
      previewVertices: null,
      hoveredVertexIndex: null,
      hoveredHandle: null,
      finishPenRequestVersion: 0,
      cancelPenRequestVersion: 0,
      convertSelectedVertexRequestVersion: 0,
      convertSelectedVertexRequestMode: null,
    }),

  requestFinishPenMode: () =>
    set((state) => ({
      finishPenRequestVersion: state.finishPenRequestVersion + 1,
    })),

  requestCancelPenMode: () =>
    set((state) => ({
      cancelPenRequestVersion: state.cancelPenRequestVersion + 1,
    })),

  requestConvertSelectedVertex: (mode) =>
    set((state) => ({
      convertSelectedVertexRequestVersion: state.convertSelectedVertexRequestVersion + 1,
      convertSelectedVertexRequestMode: mode,
    })),
}))
