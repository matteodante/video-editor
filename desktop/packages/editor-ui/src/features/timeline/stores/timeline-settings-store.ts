import { create } from 'zustand'

interface TimelineSettingsState {
  fps: number
  scrollPosition: number
  snapEnabled: boolean
  audioSkimmingEnabled: boolean
  isDirty: boolean
  dirtyVersion: number
  savedVersion: number
  isTimelineLoading: boolean
  rootCameras: unknown[]
  rootLights: unknown[]
}

interface TimelineSettingsActions {
  setFps: (fps: number) => void
  setScrollPosition: (position: number) => void
  setSnapEnabled: (enabled: boolean) => void
  toggleSnap: () => void
  setAudioSkimmingEnabled: (enabled: boolean) => void
  toggleAudioSkimming: () => void
  setIsDirty: (dirty: boolean) => void
  markDirty: () => void
  markClean: (version?: number) => void
  setTimelineLoading: (loading: boolean) => void
  setRootCameras: (cameras: unknown[]) => void
  setRootLights: (lights: unknown[]) => void
}

export const useTimelineSettingsStore = create<TimelineSettingsState & TimelineSettingsActions>()(
  (set) => ({
    fps: 30,
    scrollPosition: 0,
    snapEnabled: true,
    audioSkimmingEnabled: true,
    isDirty: false,
    dirtyVersion: 0,
    savedVersion: 0,
    isTimelineLoading: true,
    rootCameras: [],
    rootLights: [],

    setFps: (fps) => set({ fps }),
    setScrollPosition: (position) => set({ scrollPosition: position }),
    setSnapEnabled: (enabled) => set({ snapEnabled: enabled }),
    toggleSnap: () => set((state) => ({ snapEnabled: !state.snapEnabled })),
    setAudioSkimmingEnabled: (enabled) => set({ audioSkimmingEnabled: enabled }),
    toggleAudioSkimming: () =>
      set((state) => ({ audioSkimmingEnabled: !state.audioSkimmingEnabled })),
    setIsDirty: (dirty) =>
      set((state) =>
        dirty
          ? { isDirty: true, dirtyVersion: state.dirtyVersion + 1 }
          : { isDirty: false, savedVersion: state.dirtyVersion },
      ),
    markDirty: () => set((state) => ({ isDirty: true, dirtyVersion: state.dirtyVersion + 1 })),
    markClean: (version) =>
      set((state) => {
        if (version === undefined) {
          return { isDirty: false, savedVersion: state.dirtyVersion }
        }
        if (state.dirtyVersion === version) {
          return { isDirty: false, savedVersion: version }
        }
        return { savedVersion: Math.max(state.savedVersion, version) }
      }),
    setTimelineLoading: (loading) => set({ isTimelineLoading: loading }),
    setRootCameras: (cameras) => set({ rootCameras: cameras }),
    setRootLights: (lights) => set({ rootLights: lights }),
  }),
)
