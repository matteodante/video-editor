import { create } from 'zustand'
import {
  clampPointBox,
  createDefaultPlanarQuad,
  createDefaultPointBox,
} from './tracker-geometry'
import {
  DEFAULT_PLANAR_TRACK_SETTINGS,
  DEFAULT_POINT_TRACK_SETTINGS,
  normalizePlanarTrackSettings,
  normalizePointTrackSettings,
  type PlanarCornerKey,
  type PlanarQuad,
  type PlanarTrackSettings,
  type PointTrackBox,
  type PointTrackSettings,
  type TrackerBindTarget,
  type TrackerMode,
  type TrackerSampleSummary,
} from './tracker-types'

interface TrackerState {
  isActive: boolean
  sourceItemId: string | null
  targetItemId: string | null
  mode: TrackerMode
  bindTarget: TrackerBindTarget
  selectedEffectId: string | null
  pointSettings: PointTrackSettings
  planarSettings: PlanarTrackSettings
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
  setSelectedEffectId: (effectId: string | null) => void
  updatePointSettings: (patch: Partial<PointTrackSettings>) => void
  updatePlanarSettings: (patch: Partial<PlanarTrackSettings>) => void
  resetSettings: () => void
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
  selectedEffectId: null,
  pointSettings: DEFAULT_POINT_TRACK_SETTINGS,
  planarSettings: DEFAULT_PLANAR_TRACK_SETTINGS,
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
      selectedEffectId: null,
      pointSettings: DEFAULT_POINT_TRACK_SETTINGS,
      planarSettings: DEFAULT_PLANAR_TRACK_SETTINGS,
      pointA: {
        ...createDefaultPointBox(projectSize, -Math.round(projectSize.width * 0.06), 0),
        patternRadius: DEFAULT_POINT_TRACK_SETTINGS.patternRadius,
        searchRadius: DEFAULT_POINT_TRACK_SETTINGS.searchRadius,
      },
      pointB: {
        ...createDefaultPointBox(projectSize, Math.round(projectSize.width * 0.06), 0),
        patternRadius: DEFAULT_POINT_TRACK_SETTINGS.patternRadius,
        searchRadius: DEFAULT_POINT_TRACK_SETTINGS.searchRadius,
      },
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

  setSelectedEffectId: (selectedEffectId) => set({ selectedEffectId }),

  updatePointSettings: (patch) =>
    set((state) => {
      const pointSettings = normalizePointTrackSettings({ ...state.pointSettings, ...patch })
      return {
        pointSettings,
        pointA: {
          ...state.pointA,
          patternRadius: pointSettings.patternRadius,
          searchRadius: pointSettings.searchRadius,
        },
        pointB: {
          ...state.pointB,
          patternRadius: pointSettings.patternRadius,
          searchRadius: pointSettings.searchRadius,
        },
      }
    }),

  updatePlanarSettings: (patch) =>
    set((state) => ({
      planarSettings: normalizePlanarTrackSettings({ ...state.planarSettings, ...patch }),
    })),

  resetSettings: () =>
    set((state) => ({
      pointSettings: DEFAULT_POINT_TRACK_SETTINGS,
      planarSettings: DEFAULT_PLANAR_TRACK_SETTINGS,
      pointA: {
        ...state.pointA,
        patternRadius: DEFAULT_POINT_TRACK_SETTINGS.patternRadius,
        searchRadius: DEFAULT_POINT_TRACK_SETTINGS.searchRadius,
      },
      pointB: {
        ...state.pointB,
        patternRadius: DEFAULT_POINT_TRACK_SETTINGS.patternRadius,
        searchRadius: DEFAULT_POINT_TRACK_SETTINGS.searchRadius,
      },
    })),

  setTargetItemId: (targetItemId) => set({ targetItemId }),

  setPointA: (box, projectSize) =>
    set((state) => {
      const clamped = clampPointBox(box, projectSize)
      const radiiChanged =
        box.patternRadius !== state.pointA.patternRadius ||
        box.searchRadius !== state.pointA.searchRadius
      if (!radiiChanged) {
        return {
          pointA: {
            ...clamped,
            patternRadius: state.pointSettings.patternRadius,
            searchRadius: state.pointSettings.searchRadius,
          },
        }
      }
      const pointSettings = normalizePointTrackSettings({
        ...state.pointSettings,
        patternRadius: clamped.patternRadius,
        searchRadius: clamped.searchRadius,
      })
      return {
        pointSettings,
        pointA: {
          ...clamped,
          patternRadius: pointSettings.patternRadius,
          searchRadius: pointSettings.searchRadius,
        },
        pointB: {
          ...state.pointB,
          patternRadius: pointSettings.patternRadius,
          searchRadius: pointSettings.searchRadius,
        },
      }
    }),

  setPointB: (box, projectSize) =>
    set((state) => {
      const clamped = clampPointBox(box, projectSize)
      const radiiChanged =
        box.patternRadius !== state.pointB.patternRadius ||
        box.searchRadius !== state.pointB.searchRadius
      if (!radiiChanged) {
        return {
          pointB: {
            ...clamped,
            patternRadius: state.pointSettings.patternRadius,
            searchRadius: state.pointSettings.searchRadius,
          },
        }
      }
      const pointSettings = normalizePointTrackSettings({
        ...state.pointSettings,
        patternRadius: clamped.patternRadius,
        searchRadius: clamped.searchRadius,
      })
      return {
        pointSettings,
        pointA: {
          ...state.pointA,
          patternRadius: pointSettings.patternRadius,
          searchRadius: pointSettings.searchRadius,
        },
        pointB: {
          ...clamped,
          patternRadius: pointSettings.patternRadius,
          searchRadius: pointSettings.searchRadius,
        },
      }
    }),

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
    set((state) => ({
      pointA: {
        ...createDefaultPointBox(projectSize, -Math.round(projectSize.width * 0.06), 0),
        patternRadius: state.pointSettings.patternRadius,
        searchRadius: state.pointSettings.searchRadius,
      },
      pointB: {
        ...createDefaultPointBox(projectSize, Math.round(projectSize.width * 0.06), 0),
        patternRadius: state.pointSettings.patternRadius,
        searchRadius: state.pointSettings.searchRadius,
      },
      planarQuad: createDefaultPlanarQuad(projectSize),
    })),
}))
