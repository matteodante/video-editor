import { create } from 'zustand'
import type {
  CameraFocalMode,
  CameraSolveProgress,
  CameraSolveResult,
  GroundPlaneAlignment,
  GroundPlaneFit,
  HoveredTargetTriangle,
  TrackPointColorMode,
} from './camera-tracker-types'

export interface CameraTrackerContextMenuPos {
  x: number
  y: number
}

interface CameraTrackerState {
  isActive: boolean
  sourceItemId: string | null
  isSolving: boolean
  progress: CameraSolveProgress | null
  focalMode: CameraFocalMode
  fixedFocalMm: number
  pointSize: number
  colorMode: TrackPointColorMode
  solve: CameraSolveResult | null
  groundPlane: GroundPlaneFit | null
  selectedPointIds: number[]
  hoveredTriangle: HoveredTargetTriangle | null
  contextMenu: CameraTrackerContextMenuPos | null
  error: string | null
}

interface CameraTrackerActions {
  startSession: (sourceItemId: string) => void
  stopSession: () => void
  setSolving: (isSolving: boolean) => void
  setProgress: (progress: CameraSolveProgress | null) => void
  setSolve: (solve: CameraSolveResult | null) => void
  applyGroundPlaneAlignment: (alignment: GroundPlaneAlignment) => void
  setSelectedPointIds: (ids: number[]) => void
  togglePointId: (id: number) => void
  setHoveredTriangle: (triangle: HoveredTargetTriangle | null) => void
  setContextMenu: (pos: CameraTrackerContextMenuPos | null) => void
  setFocalMode: (mode: CameraFocalMode) => void
  setFixedFocalMm: (mm: number) => void
  setPointSize: (size: number) => void
  setColorMode: (mode: TrackPointColorMode) => void
  setError: (error: string | null) => void
  clearSolve: () => void
}

export const useCameraTrackerStore = create<CameraTrackerState & CameraTrackerActions>((set) => ({
  isActive: false,
  sourceItemId: null,
  isSolving: false,
  progress: null,
  focalMode: 'auto',
  fixedFocalMm: 50,
  pointSize: 5,
  colorMode: 'depth',
  solve: null,
  groundPlane: null,
  selectedPointIds: [],
  hoveredTriangle: null,
  contextMenu: null,
  error: null,

  startSession: (sourceItemId) =>
    set({
      isActive: true,
      sourceItemId,
      isSolving: false,
      progress: null,
      error: null,
      contextMenu: null,
    }),

  stopSession: () =>
    set({
      isActive: false,
      isSolving: false,
      hoveredTriangle: null,
      contextMenu: null,
    }),

  setSolving: (isSolving) =>
    set((state) => ({
      isSolving,
      error: isSolving ? null : state.error,
    })),

  setProgress: (progress) => set({ progress }),

  setSolve: (solve) =>
    set({
      solve,
      isSolving: false,
      groundPlane: null,
      selectedPointIds: [],
      hoveredTriangle: null,
      contextMenu: null,
      error: null,
    }),

  applyGroundPlaneAlignment: (alignment) =>
    set({
      solve: alignment.alignedSolve,
      groundPlane: alignment.plane,
      contextMenu: null,
    }),

  setSelectedPointIds: (selectedPointIds) => set({ selectedPointIds }),

  togglePointId: (id) =>
    set((state) => ({
      selectedPointIds: state.selectedPointIds.includes(id)
        ? state.selectedPointIds.filter((existing) => existing !== id)
        : [...state.selectedPointIds, id],
    })),

  setHoveredTriangle: (hoveredTriangle) => set({ hoveredTriangle }),

  setContextMenu: (contextMenu) => set({ contextMenu }),

  setFocalMode: (focalMode) => set({ focalMode }),

  setFixedFocalMm: (mm) =>
    set({ fixedFocalMm: Math.max(8, Math.min(400, Number.isFinite(mm) ? mm : 50)) }),

  setPointSize: (size) =>
    set({ pointSize: Math.max(2, Math.min(14, Number.isFinite(size) ? size : 5)) }),

  setColorMode: (colorMode) => set({ colorMode }),

  setError: (error) => set({ error, isSolving: false }),

  clearSolve: () =>
    set({
      solve: null,
      groundPlane: null,
      selectedPointIds: [],
      hoveredTriangle: null,
      contextMenu: null,
      progress: null,
      error: null,
    }),
}))
