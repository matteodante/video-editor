import { create } from 'zustand'
import type { AudioBridge, AudioTelemetry } from '@editor/host-bridge'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import type { PlaybackState, PlaybackActions } from './types'
import { getNextShuttleRate } from './shuttle'
import {
  DEFAULT_PLAYBACK_PREFS,
  normalizePreviewQuality,
  pickPlaybackPrefs,
  usePlaybackPrefsStore,
  type PlaybackPrefsState,
} from './prefs-store'

type AudioTelemetryListener = (telemetry: AudioTelemetry, atAbs: number) => void

interface SharedTelemetryPoller {
  listeners: Map<AudioTelemetryListener, number>
  timer: number | null
  intervalMs: number
  inFlight: boolean
}

const telemetryPollers = new WeakMap<AudioBridge, SharedTelemetryPoller>()

export function subscribeNativeAudioTelemetry(
  audioBridge: AudioBridge,
  listener: AudioTelemetryListener,
  intervalMs = 50,
): () => void {
  let poller = telemetryPollers.get(audioBridge)
  if (!poller) {
    poller = {
      listeners: new Map(),
      timer: null,
      intervalMs,
      inFlight: false,
    }
    telemetryPollers.set(audioBridge, poller)
  }

  const runPoll = () => {
    if (!poller || poller.inFlight || poller.listeners.size === 0) return
    poller.inFlight = true
    void audioBridge
      .telemetry()
      .then((telemetry) => {
        if (poller.listeners.size === 0) return
        const atAbs = performance.timeOrigin + performance.now()
        for (const fn of [...poller.listeners.keys()]) {
          fn(telemetry, atAbs)
        }
      })
      .catch(() => {})
      .finally(() => {
        if (poller) poller.inFlight = false
      })
  }

  const syncTimer = () => {
    if (!poller) return
    if (poller.listeners.size === 0) {
      if (poller.timer !== null) {
        globalThis.clearInterval(poller.timer)
        poller.timer = null
      }
      return
    }
    let minInterval = Infinity
    for (const ms of poller.listeners.values()) {
      if (ms < minInterval) minInterval = ms
    }
    const targetInterval = Math.max(16, Math.round(minInterval))
    if (poller.timer === null || poller.intervalMs !== targetInterval) {
      if (poller.timer !== null) {
        globalThis.clearInterval(poller.timer)
      }
      poller.intervalMs = targetInterval
      poller.timer = globalThis.setInterval(runPoll, targetInterval) as unknown as number
    }
  }

  const wasEmpty = poller.listeners.size === 0
  poller.listeners.set(listener, intervalMs)
  syncTimer()
  if (wasEmpty) {
    runPoll()
  }

  return () => {
    if (!poller) return
    poller.listeners.delete(listener)
    syncTimer()
  }
}

const goToTimeListeners = new Set<() => void>()

export function subscribeGoToTimeFocus(listener: () => void): () => void {
  goToTimeListeners.add(listener)
  return () => {
    goToTimeListeners.delete(listener)
  }
}

export function requestGoToTimeFocus(): void {
  for (const listener of goToTimeListeners) {
    listener()
  }
}

function clearDisplayedFrame(): void {
  usePreviewBridgeStore.getState().setDisplayedFrame(null)
}

function normalizeFrame(frame: number): number {
  if (!Number.isFinite(frame)) return 0
  return Math.max(0, Math.round(frame))
}

function enterPlayback(state: PlaybackState & PlaybackActions) {
  if (state.isPlaying && state.previewFrame === null && state.previewItemId === null) {
    return state
  }
  if (state.previewFrame === null && state.previewItemId === null) {
    return { isPlaying: true }
  }
  const nextEpoch = state.frameUpdateEpoch + 1
  return {
    isPlaying: true,
    previewFrame: null,
    previewItemId: null,
    previewFrameEpoch: nextEpoch,
    frameUpdateEpoch: nextEpoch,
  }
}

function enterNormalPlayback(state: PlaybackState & PlaybackActions) {
  const playbackState = enterPlayback(state)
  if (playbackState === state) {
    if (state.playbackRate === 1 && state.transportMode === 'normal') {
      return state.playbackScrubResumeTransport === null
        ? state
        : { playbackScrubResumeTransport: null }
    }
    return {
      playbackRate: 1,
      transportMode: 'normal' as const,
      playbackScrubResumeTransport: null,
    }
  }
  return {
    ...playbackState,
    playbackRate: 1,
    transportMode: 'normal' as const,
    playbackScrubResumeTransport: null,
  }
}

function enterShuttlePlayback(
  state: PlaybackState & PlaybackActions,
  direction: -1 | 1,
) {
  const playbackState = enterPlayback(state)
  return {
    ...(playbackState === state ? {} : playbackState),
    playbackRate: state.isPlaying
      ? getNextShuttleRate(state.playbackRate, direction)
      : direction,
    transportMode: 'shuttle' as const,
    playbackScrubResumeTransport: null,
  }
}

function updatePausedScrubFrame(
  state: PlaybackState & PlaybackActions,
  frame: number,
  itemId?: string | null,
) {
  const nextFrame = normalizeFrame(frame)
  const nextItemId = itemId ?? null
  if (
    state.currentFrame === nextFrame &&
    state.previewFrame === null &&
    nextItemId === null
  ) {
    return state
  }
  if (
    state.currentFrame === nextFrame &&
    state.previewFrame === nextFrame &&
    state.previewItemId === nextItemId
  ) {
    return state
  }
  const nextEpoch = state.frameUpdateEpoch + 1
  return {
    currentFrame: nextFrame,
    currentFrameEpoch: nextEpoch,
    previewFrame: nextFrame,
    previewItemId: nextItemId,
    previewFrameEpoch: nextEpoch,
    frameUpdateEpoch: nextEpoch,
  }
}

const initialPrefs = pickPlaybackPrefs(usePlaybackPrefsStore.getState())

const playbackStore = create<PlaybackState & PlaybackActions>()((set, get) => ({
  currentFrame: 0,
  currentFrameEpoch: 0,
  isPlaying: false,
  playbackRate: 1,
  transportMode: 'normal',
  playbackScrubResumeTransport: null,
  loop: initialPrefs.loop,
  volume: initialPrefs.volume,
  muted: initialPrefs.muted,
  masterBusDb: 0,
  busAudioEq: undefined,
  zoom: initialPrefs.zoom,
  previewFrame: null,
  previewFrameEpoch: 0,
  frameUpdateEpoch: 0,
  previewItemId: null,
  useProxy: initialPrefs.useProxy,
  previewQuality: initialPrefs.previewQuality,
  hdrView: initialPrefs.hdrView,
  compositionVisualFrozen: false,

  setCurrentFrame: (frame) => {
    clearDisplayedFrame()
    set((state) => {
      const nextFrame = normalizeFrame(frame)
      if (state.currentFrame === nextFrame) return state
      const nextEpoch = state.frameUpdateEpoch + 1
      return {
        currentFrame: nextFrame,
        currentFrameEpoch: nextEpoch,
        frameUpdateEpoch: nextEpoch,
      }
    })
  },
  setScrubFrame: (frame, itemId) => {
    if (!get().isPlaying) {
      clearDisplayedFrame()
    }
    set((state) => (state.isPlaying ? state : updatePausedScrubFrame(state, frame, itemId)))
  },
  finishScrub: (frame) => {
    clearDisplayedFrame()
    set((state) => {
      const nextFrame = normalizeFrame(frame)
      if (
        state.currentFrame === nextFrame &&
        state.previewFrame === null &&
        state.previewItemId === null &&
        !state.compositionVisualFrozen
      ) {
        return state
      }
      const nextEpoch = state.frameUpdateEpoch + 1
      return {
        currentFrame: nextFrame,
        currentFrameEpoch: nextEpoch,
        previewFrame: null,
        previewItemId: null,
        previewFrameEpoch: nextEpoch,
        frameUpdateEpoch: nextEpoch,
        compositionVisualFrozen: false,
      }
    })
  },
  beginPlaybackScrub: () =>
    set((state) => ({
      isPlaying: false,
      playbackRate: 1,
      transportMode: 'normal',
      playbackScrubResumeTransport: state.isPlaying
        ? {
            playbackRate: state.playbackRate,
            transportMode: state.transportMode,
          }
        : null,
    })),
  resumePlaybackAfterScrub: () =>
    set((state) => {
      const resumeTransport = state.playbackScrubResumeTransport
      if (!resumeTransport) return state
      if (state.isPlaying) {
        return { playbackScrubResumeTransport: null }
      }
      return {
        isPlaying: true,
        playbackRate: resumeTransport.playbackRate,
        transportMode: resumeTransport.transportMode,
        playbackScrubResumeTransport: null,
      }
    }),
  cancelPlaybackScrubResume: () =>
    set((state) =>
      state.playbackScrubResumeTransport === null
        ? state
        : { playbackScrubResumeTransport: null },
    ),
  play: () => set(enterNormalPlayback),
  pause: () => {
    clearDisplayedFrame()
    set((state) =>
      state.isPlaying ||
      state.playbackRate !== 1 ||
      state.transportMode !== 'normal' ||
      state.playbackScrubResumeTransport !== null
        ? {
            isPlaying: false,
            playbackRate: 1,
            transportMode: 'normal',
            playbackScrubResumeTransport: null,
          }
        : state,
    )
  },
  togglePlayPause: () => {
    if (get().isPlaying) {
      clearDisplayedFrame()
    }
    set((state) =>
      state.isPlaying
        ? {
            isPlaying: false,
            playbackRate: 1,
            transportMode: 'normal',
            playbackScrubResumeTransport: null,
          }
        : enterNormalPlayback(state),
    )
  },
  shuttleForward: () => set((state) => enterShuttlePlayback(state, 1)),
  shuttleReverse: () => set((state) => enterShuttlePlayback(state, -1)),
  setPlaybackRate: (rate) =>
    set({ playbackRate: rate, playbackScrubResumeTransport: null }),
  toggleLoop: () => {
    const next = !get().loop
    set({ loop: next })
    usePlaybackPrefsStore.getState().setLoop(next)
  },
  setVolume: (volume) => {
    set({ volume })
    usePlaybackPrefsStore.getState().setVolume(volume)
  },
  toggleMute: () => {
    const next = !get().muted
    set({ muted: next })
    usePlaybackPrefsStore.getState().setMuted(next)
  },
  setMuted: (muted) => {
    set((state) => (state.muted === muted ? state : { muted }))
    usePlaybackPrefsStore.getState().setMuted(muted)
  },
  setMasterBusDb: (masterBusDb) =>
    set({ masterBusDb: Math.max(-60, Math.min(12, masterBusDb)) }),
  setBusAudioEq: (busAudioEq) => set({ busAudioEq }),
  setZoom: (zoom) => {
    set({ zoom })
    usePlaybackPrefsStore.getState().setZoom(zoom)
  },
  setPreviewFrame: (frame, itemId) => {
    if (frame === null || !get().isPlaying) {
      clearDisplayedFrame()
    }
    set((state) => {
      if (state.isPlaying && frame !== null) return state
      const nextFrame = frame == null ? null : normalizeFrame(frame)
      const nextItemId = frame == null ? null : (itemId ?? null)
      if (state.previewFrame === nextFrame && state.previewItemId === nextItemId) {
        return state
      }
      const nextEpoch = state.frameUpdateEpoch + 1
      return {
        previewFrame: nextFrame,
        previewItemId: nextItemId,
        previewFrameEpoch: nextEpoch,
        frameUpdateEpoch: nextEpoch,
      }
    })
  },
  toggleUseProxy: () => {
    const next = !get().useProxy
    set({ useProxy: next })
    usePlaybackPrefsStore.getState().setUseProxy(next)
  },
  setPreviewQuality: (quality) => {
    const nextQuality = normalizePreviewQuality(quality)
    set((state) => (state.previewQuality === nextQuality ? state : { previewQuality: nextQuality }))
    usePlaybackPrefsStore.getState().setPreviewQuality(nextQuality)
  },
  toggleHdrView: () => {
    const next = !get().hdrView
    set({ hdrView: next })
    usePlaybackPrefsStore.getState().setHdrView(next)
  },
  setCompositionVisualFrozen: (frozen) =>
    set((state) =>
      state.compositionVisualFrozen === frozen ? state : { compositionVisualFrozen: frozen },
    ),
}))

const PLAYBACK_PREF_KEYS = Object.keys(DEFAULT_PLAYBACK_PREFS) as Array<keyof PlaybackPrefsState>

function syncPrefsToPlayback(
  prefs: PlaybackPrefsState,
  resetTransport: boolean,
  prevPrefs?: PlaybackPrefsState,
): void {
  playbackStore.setState((current) => {
    const next: Partial<PlaybackState> = {}
    let changed = false
    for (const key of PLAYBACK_PREF_KEYS) {
      if (prevPrefs && prefs[key] === prevPrefs[key]) continue
      if (current[key] !== prefs[key]) {
        ;(next as Record<string, unknown>)[key] = prefs[key]
        changed = true
      }
    }
    if (resetTransport) {
      if (current.isPlaying) {
        next.isPlaying = false
        changed = true
      }
      if (current.playbackRate !== 1) {
        next.playbackRate = 1
        changed = true
      }
      if (current.transportMode !== 'normal') {
        next.transportMode = 'normal'
        changed = true
      }
    }
    return changed ? next : current
  })
}

usePlaybackPrefsStore.subscribe((state, prev) => {
  syncPrefsToPlayback(state, false, prev)
})

const playbackPersistApi = {
  ...usePlaybackPrefsStore.persist,
  rehydrate: async () => {
    await usePlaybackPrefsStore.persist.rehydrate()
    syncPrefsToPlayback(usePlaybackPrefsStore.getState(), true)
  },
}

export const usePlaybackStore = Object.assign(playbackStore, {
  persist: playbackPersistApi,
})
