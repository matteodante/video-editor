import { create } from 'zustand'
import type { ProjectMarker } from '@/types/timeline'

interface MarkersState {
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
}

interface MarkersActions {
  setMarkers: (markers: ProjectMarker[]) => void
  setInPoint: (frame: number | null) => void
  setOutPoint: (frame: number | null) => void
  setInOutPoints: (inPoint: number | null, outPoint: number | null) => void

  addMarker: (frame: number, color?: string, label?: string) => void
  updateMarker: (id: string, updates: Partial<Omit<ProjectMarker, 'id'>>) => void
  removeMarker: (id: string) => void
  clearAllMarkers: () => void

  clearInOutPoints: () => void
}

export const useMarkersStore = create<MarkersState & MarkersActions>()((set) => ({
  markers: [],
  inPoint: null,
  outPoint: null,

  setMarkers: (markers) => set({ markers }),
  setInPoint: (frame) => set({ inPoint: frame }),
  setOutPoint: (frame) => set({ outPoint: frame }),
  setInOutPoints: (inPoint, outPoint) => set({ inPoint, outPoint }),

  addMarker: (frame, color = '#3B82F6', label = '') =>
    set((state) => ({
      markers: [
        ...state.markers,
        {
          id: crypto.randomUUID(),
          frame,
          color,
          label,
        },
      ],
    })),

  updateMarker: (id, updates) =>
    set((state) => ({
      markers: state.markers.map((m) => (m.id === id ? { ...m, ...updates } : m)),
    })),

  removeMarker: (id) =>
    set((state) => ({
      markers: state.markers.filter((m) => m.id !== id),
    })),

  clearAllMarkers: () => set({ markers: [] }),

  clearInOutPoints: () => set({ inPoint: null, outPoint: null }),
}))
