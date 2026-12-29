import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import type { PreviewQuality } from './types'

export interface PlaybackPrefsState {
  zoom: number
  volume: number
  muted: boolean
  loop: boolean
  useProxy: boolean
  previewQuality: PreviewQuality
  hdrView: boolean
}

export interface PlaybackPrefsActions {
  setZoom: (zoom: number) => void
  setVolume: (volume: number) => void
  setMuted: (muted: boolean) => void
  setLoop: (loop: boolean) => void
  setUseProxy: (useProxy: boolean) => void
  setPreviewQuality: (quality: PreviewQuality) => void
  setHdrView: (hdrView: boolean) => void
}

export const DEFAULT_PLAYBACK_PREFS: PlaybackPrefsState = {
  zoom: -1,
  volume: 1,
  muted: false,
  loop: false,
  useProxy: true,
  previewQuality: 1,
  hdrView: false,
}

export function normalizePreviewQuality(quality: PreviewQuality): PreviewQuality {
  if (quality === 0.5 || quality === 0.33 || quality === 0.25) {
    return quality
  }
  return 1
}

export function pickPlaybackPrefs(state: PlaybackPrefsState): PlaybackPrefsState {
  return {
    zoom: state.zoom,
    volume: state.volume,
    muted: state.muted,
    loop: state.loop,
    useProxy: state.useProxy,
    previewQuality: state.previewQuality,
    hdrView: state.hdrView,
  }
}

export type PlaybackPrefsStore = PlaybackPrefsState & PlaybackPrefsActions

/**
 * Dedicated persisted playback preferences store (`localStorage` key `'playback-storage'`).
 * Kept separate from the 60 Hz runtime `usePlaybackStore` so `setCurrentFrame` never invokes
 * Zustand `persist` / `JSON.stringify` / `localStorage.setItem`.
 */
export const usePlaybackPrefsStore = create<PlaybackPrefsStore>()(
  persist(
    (set) => ({
      ...DEFAULT_PLAYBACK_PREFS,
      setZoom: (zoom) => set((s) => (s.zoom === zoom ? s : { zoom })),
      setVolume: (volume) => set((s) => (s.volume === volume ? s : { volume })),
      setMuted: (muted) => set((s) => (s.muted === muted ? s : { muted })),
      setLoop: (loop) => set((s) => (s.loop === loop ? s : { loop })),
      setUseProxy: (useProxy) => set((s) => (s.useProxy === useProxy ? s : { useProxy })),
      setPreviewQuality: (quality) =>
        set((s) => {
          const nextQuality = normalizePreviewQuality(quality)
          return s.previewQuality === nextQuality ? s : { previewQuality: nextQuality }
        }),
      setHdrView: (hdrView) => set((s) => (s.hdrView === hdrView ? s : { hdrView })),
    }),
    {
      name: 'playback-storage',
      partialize: (state): PlaybackPrefsState => pickPlaybackPrefs(state),
      merge: (persistedState, currentState) => {
        const persisted = (persistedState ?? {}) as Partial<PlaybackPrefsState>
        return {
          ...currentState,
          ...DEFAULT_PLAYBACK_PREFS,
          ...persisted,
          previewQuality: normalizePreviewQuality(
            persisted.previewQuality ?? DEFAULT_PLAYBACK_PREFS.previewQuality,
          ),
        }
      },
    },
  ),
)
