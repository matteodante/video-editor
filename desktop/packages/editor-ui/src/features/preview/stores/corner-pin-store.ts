import { create } from 'zustand'
import type { TimelineItemCornerPin } from '@/types/timeline'

export type CornerPinHandle = 'topLeft' | 'topRight' | 'bottomRight' | 'bottomLeft'

export type CornerPinValues = TimelineItemCornerPin

interface CornerPinEditorState {
  isEditing: boolean
  editingItemId: string | null
  draggingHandle: CornerPinHandle | null
  hoveredHandle: CornerPinHandle | null
  previewCornerPin: CornerPinValues | null
}

interface CornerPinEditorActions {
  startEditing: (itemId: string) => void
  stopEditing: () => void
  setDragging: (handle: CornerPinHandle | null) => void
  setHovered: (handle: CornerPinHandle | null) => void
  setPreview: (itemId: string, pin: CornerPinValues) => void
  clearPreview: () => void
}

export const useCornerPinStore = create<CornerPinEditorState & CornerPinEditorActions>()((set) => ({
  isEditing: false,
  editingItemId: null,
  draggingHandle: null,
  hoveredHandle: null,
  previewCornerPin: null,

  startEditing: (itemId) =>
    set({
      isEditing: true,
      editingItemId: itemId,
      draggingHandle: null,
      hoveredHandle: null,
      previewCornerPin: null,
    }),

  stopEditing: () =>
    set({
      isEditing: false,
      editingItemId: null,
      draggingHandle: null,
      hoveredHandle: null,
      previewCornerPin: null,
    }),

  setDragging: (handle) => set({ draggingHandle: handle }),
  setHovered: (handle) => set({ hoveredHandle: handle }),
  setPreview: (itemId, pin) => set({ editingItemId: itemId, previewCornerPin: pin }),
  clearPreview: () => set((state) => ({
    editingItemId: state.isEditing ? state.editingItemId : null,
    previewCornerPin: null,
    draggingHandle: null,
  })),
}))
