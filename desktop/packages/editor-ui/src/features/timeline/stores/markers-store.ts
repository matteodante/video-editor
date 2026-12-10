import { create } from 'zustand'
import type { ProjectMarker } from '@/types/timeline'

/**
 * Which timeline mark the editor filled in itself rather than the user. Setting
 * an In with no Out fills the Out with the timeline end, and setting an Out with
 * no In fills the In with 0; those filled marks frame the export range and
 * playback like any mark, but a source edit must not treat them as record marks.
 */
export type InOutAutoMark = 'in' | 'out' | null

interface MarkersState {
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
  autoMark: InOutAutoMark
}

interface MarkersActions {
  setMarkers: (markers: ProjectMarker[]) => void
  /** Sets the In as a user mark. */
  setInPoint: (frame: number | null) => void
  /** Sets the Out as a user mark. */
  setOutPoint: (frame: number | null) => void
  /** Sets both marks; `autoMark` names the side the editor filled in (none by default). */
  setInOutPoints: (inPoint: number | null, outPoint: number | null, autoMark?: InOutAutoMark) => void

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
  autoMark: null,

  setMarkers: (markers) => set({ markers }),
  setInPoint: (frame) =>
    set((state) => ({ inPoint: frame, autoMark: state.autoMark === 'in' ? null : state.autoMark })),
  setOutPoint: (frame) =>
    set((state) => ({ outPoint: frame, autoMark: state.autoMark === 'out' ? null : state.autoMark })),
  setInOutPoints: (inPoint, outPoint, autoMark = null) => set({ inPoint, outPoint, autoMark }),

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

  clearInOutPoints: () => set({ inPoint: null, outPoint: null, autoMark: null }),
}))
