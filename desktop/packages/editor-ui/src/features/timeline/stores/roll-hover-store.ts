import { create } from 'zustand'

interface RollHoverState {
  sourceItemId: string | null
  neighborItemId: string | null
  neighborEdge: 'start' | 'end' | null
  setRollHover: (sourceId: string, neighborId: string, edge: 'start' | 'end') => void
  clearRollHover: (sourceId: string) => void
}

export const useRollHoverStore = create<RollHoverState>()((set, get) => ({
  sourceItemId: null,
  neighborItemId: null,
  neighborEdge: null,

  setRollHover: (sourceId, neighborId, edge) => {
    const state = get()
    if (
      state.sourceItemId === sourceId &&
      state.neighborItemId === neighborId &&
      state.neighborEdge === edge
    )
      return
    set({ sourceItemId: sourceId, neighborItemId: neighborId, neighborEdge: edge })
  },

  clearRollHover: (sourceId) => {
    if (get().sourceItemId !== sourceId) return
    set({ sourceItemId: null, neighborItemId: null, neighborEdge: null })
  },
}))
