import { create } from 'zustand'
import {
  clampPointBox,
  createDefaultPlanarQuad,
  createDefaultPointBox,
} from './tracker-geometry'
import type {
  PlanarCornerKey,
  PlanarQuad,
  PointTrackBox,
  TrackerBindTarget,
  TrackerMode,
  TrackerSampleSummary,
} from './tracker-types'

interface TrackerState {
  isActive: boolean
  sourceItemId: string | null
  targetItemId: string | null
  mode: TrackerMode
  bindTarget: TrackerBindTarget
  pointA: PointTrackBox
  pointB: PointTrackBox
  planarQuad: PlanarQuad
  showPerspectiveGrid: boolean
  isTracking: boolean
  progressFrame: number | null
  lastConfidence: number | null
  trackedSamples: TrackerSampleSummary[]
}

interface TrackerActions {
  startSession: (
    sourceItemId: string,
    projectSize: { width: number; height: number },
    mode?: TrackerMode,
  ) => void
  stopSession: () => void
  setMode: (mode: TrackerMode) => void
  setBindTarget: (target: TrackerBindTarget) => void
  setTargetItemId: (itemId: string | null) => void
  setPointA: (box: PointTrackBox, projectSize: { width: number; height: number }) => void
  setPointB: (box: PointTrackBox, projectSize: { width: number; height: number }) => void
  setPlanarCorner: (corner: PlanarCornerKey, pos: [number, number]) => void
  setPlanarQuad: (quad: PlanarQuad) => void
  setShowPerspectiveGrid: (show: boolean) => void
  setTrackingStatus: (isTracking: boolean, progressFrame?: number | null) => void
  setTrackedSamples: (samples: TrackerSampleSummary[]) => void
  clearSamples: () => void
  resetRegions: (projectSize: { width: number; height: number }) => void
}

const INITIAL_SIZE = { width: 1920, height: 1080 }

const defaultBindTargetForMode = (mode: TrackerMode): TrackerBindTarget => {
  switch (mode) {
    case 'planar':
      return 'corner-pin'
    case 'mask':
      return 'mask-path'
    case 'point':
    case 'two-point':
      return 'transform'
  }
}

export const useTrackerStore = create<TrackerState & TrackerActions>((set) => ({
  isActive: false,
  sourceItemId: null,
  targetItemId: null,
  mode: 'point',
  bindTarget: 'transform',
  pointA: createDefaultPointBox(INITIAL_SIZE, -60, 0),
  pointB: createDefaultPointBox(INITIAL_SIZE, 60, 0),
  planarQuad: createDefaultPlanarQuad(INITIAL_SIZE),
  showPerspectiveGrid: true,
  isTracking: false,
  progressFrame: null,
  lastConfidence: null,
  trackedSamples: [],

  startSession: (sourceItemId, projectSize, mode = 'point') =>
    set({
      isActive: true,
      sourceItemId,
      targetItemId: sourceItemId,
      mode,
      bindTarget: defaultBindTargetForMode(mode),
      pointA: createDefaultPointBox(projectSize, -Math.round(projectSize.width * 0.06), 0),
      pointB: createDefaultPointBox(projectSize, Math.round(projectSize.width * 0.06), 0),
      planarQuad: createDefaultPlanarQuad(projectSize),
      isTracking: false,
      progressFrame: null,
      lastConfidence: null,
      trackedSamples: [],
    }),

  stopSession: () =>
    set({
      isActive: false,
      isTracking: false,
      progressFrame: null,
    }),

  setMode: (mode) =>
    set({
      mode,
      bindTarget: defaultBindTargetForMode(mode),
    }),

  setBindTarget: (bindTarget) => set({ bindTarget }),

  setTargetItemId: (targetItemId) => set({ targetItemId }),

  setPointA: (box, projectSize) => set({ pointA: clampPointBox(box, projectSize) }),

  setPointB: (box, projectSize) => set({ pointB: clampPointBox(box, projectSize) }),

  setPlanarCorner: (corner, pos) =>
    set((state) => ({
      planarQuad: {
        ...state.planarQuad,
        [corner]: pos,
      },
    })),

  setPlanarQuad: (planarQuad) => set({ planarQuad }),

  setShowPerspectiveGrid: (showPerspectiveGrid) => set({ showPerspectiveGrid }),

  setTrackingStatus: (isTracking, progressFrame = null) =>
    set({ isTracking, progressFrame }),

  setTrackedSamples: (trackedSamples) =>
    set({
      trackedSamples,
      lastConfidence:
        trackedSamples.length > 0
          ? trackedSamples[trackedSamples.length - 1]!.confidence
          : null,
    }),

  clearSamples: () => set({ trackedSamples: [], lastConfidence: null }),

  resetRegions: (projectSize) =>
    set({
      pointA: createDefaultPointBox(projectSize, -Math.round(projectSize.width * 0.06), 0),
      pointB: createDefaultPointBox(projectSize, Math.round(projectSize.width * 0.06), 0),
      planarQuad: createDefaultPlanarQuad(projectSize),
    }),
}))
