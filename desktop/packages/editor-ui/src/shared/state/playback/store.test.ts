import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AudioBridge, AudioTelemetry } from '@editor/host-bridge'
import { getResolvedPlaybackFrame } from './frame-resolution'
import { usePlaybackPrefsStore } from './prefs-store'
import { subscribeNativeAudioTelemetry, usePlaybackStore } from './store'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'

// The persist middleware takes `window.localStorage` when the store module loads, so it exists first.
const storageSpy = vi.hoisted(() => {
  const items = new Map<string, string>()
  const setItem = vi.fn((key: string, value: string) => void items.set(key, value))
  const localStorage = {
    getItem: (key: string) => items.get(key) ?? null,
    setItem,
    removeItem: (key: string) => void items.delete(key),
  }
  Object.defineProperty(globalThis, 'window', { value: { localStorage }, configurable: true })
  return { items, setItem }
})
const stored = storageSpy.items

function savedPlayback(): Record<string, unknown> {
  return JSON.parse(stored.get('playback-storage') ?? '{}').state ?? {}
}

describe('usePlaybackStore displayedFrame clearing', () => {
  beforeEach(() => {
    usePlaybackStore.setState({
      currentFrame: 0,
      currentFrameEpoch: 0,
      isPlaying: false,
      playbackRate: 1,
      transportMode: 'normal',
      playbackScrubResumeTransport: null,
      previewFrame: null,
      previewFrameEpoch: 0,
      frameUpdateEpoch: 0,
      previewItemId: null,
      compositionVisualFrozen: false,
    })
    usePreviewBridgeStore.getState().setDisplayedFrame(null)
  })

  it('clears displayedFrame on setCurrentFrame, setScrubFrame, finishScrub, setPreviewFrame, pause, and togglePlayPause', () => {
    const resolved = () =>
      getResolvedPlaybackFrame({
        ...usePlaybackStore.getState(),
        displayedFrame: usePreviewBridgeStore.getState().displayedFrame,
      })

    usePreviewBridgeStore.getState().setDisplayedFrame(42)
    expect(resolved()).toBe(42)
    usePlaybackStore.getState().setCurrentFrame(10)
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()
    expect(resolved()).toBe(10)

    usePreviewBridgeStore.getState().setDisplayedFrame(42)
    usePlaybackStore.getState().setCurrentFrame(10)
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()

    usePreviewBridgeStore.getState().setDisplayedFrame(42)
    usePlaybackStore.getState().setScrubFrame(25)
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()
    expect(resolved()).toBe(25)

    usePreviewBridgeStore.getState().setDisplayedFrame(42)
    usePlaybackStore.getState().finishScrub(30)
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()
    expect(resolved()).toBe(30)

    usePreviewBridgeStore.getState().setDisplayedFrame(42)
    usePlaybackStore.getState().setPreviewFrame(55)
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()
    expect(resolved()).toBe(55)

    usePlaybackStore.getState().play()
    usePreviewBridgeStore.getState().setDisplayedFrame(42)
    usePlaybackStore.getState().pause()
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()

    usePlaybackStore.getState().play()
    usePreviewBridgeStore.getState().setDisplayedFrame(77)
    usePlaybackStore.getState().togglePlayPause()
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()
  })
})

describe('usePlaybackStore HDR view', () => {
  beforeEach(() => {
    usePlaybackStore.setState(usePlaybackStore.getInitialState())
  })

  it('starts on the SDR view, and saves each toggle', () => {
    expect(usePlaybackStore.getState().hdrView).toBe(false)

    usePlaybackStore.getState().toggleHdrView()
    expect(usePlaybackStore.getState().hdrView).toBe(true)
    expect(savedPlayback().hdrView).toBe(true)

    usePlaybackStore.getState().toggleHdrView()
    expect(usePlaybackStore.getState().hdrView).toBe(false)
    expect(savedPlayback().hdrView).toBe(false)
  })

  it('restores the saved HDR view, and the SDR view from a state saved before it existed', async () => {
    stored.set('playback-storage', JSON.stringify({ state: { hdrView: true }, version: 0 }))
    await usePlaybackStore.persist.rehydrate()
    expect(usePlaybackStore.getState().hdrView).toBe(true)

    usePlaybackStore.setState(usePlaybackStore.getInitialState())
    stored.set('playback-storage', JSON.stringify({ state: { useProxy: false }, version: 0 }))
    await usePlaybackStore.persist.rehydrate()
    expect(usePlaybackStore.getState()).toMatchObject({ useProxy: false, hdrView: false })
  })

  it('never calls localStorage.setItem during 60fps currentFrame/scrub/transport updates while persisting preferences', () => {
    storageSpy.setItem.mockClear()
    usePlaybackStore.getState().play()
    for (let frame = 1; frame <= 60; frame += 1) {
      usePlaybackStore.getState().setCurrentFrame(frame)
    }
    usePlaybackStore.getState().pause()
    usePlaybackStore.getState().setScrubFrame(12)
    usePlaybackStore.getState().finishScrub(15)
    expect(storageSpy.setItem).not.toHaveBeenCalled()

    usePlaybackStore.getState().setPreviewQuality(0.5)
    expect(storageSpy.setItem).toHaveBeenCalledTimes(1)
    expect(savedPlayback().previewQuality).toBe(0.5)
  })

  it('syncs only changed pref keys so direct usePlaybackStore.setState edits to unrelated prefs are not clobbered', () => {
    usePlaybackPrefsStore.setState({ loop: false, zoom: -1, volume: 1, previewQuality: 1 })
    usePlaybackStore.setState({ loop: true, zoom: 2.5, volume: 1, previewQuality: 1 })

    // Updating volume via store action must not clobber direct setState edits to loop or zoom.
    usePlaybackStore.getState().setVolume(0.4)
    expect(usePlaybackStore.getState()).toMatchObject({
      volume: 0.4,
      loop: true,
      zoom: 2.5,
      previewQuality: 1,
    })

    // Updating previewQuality directly in usePlaybackPrefsStore must sync only previewQuality.
    usePlaybackPrefsStore.getState().setPreviewQuality(0.5)
    expect(usePlaybackStore.getState()).toMatchObject({
      volume: 0.4,
      loop: true,
      zoom: 2.5,
      previewQuality: 0.5,
    })
  })
})

describe('subscribeNativeAudioTelemetry', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('shares one telemetry IPC poll across multiple subscribers and cleans up on unsubscribe', async () => {
    const sample: AudioTelemetry = {
      samplePosition: 0,
      timeSeconds: 1.5,
      frame: 45,
      playing: true,
      peakL: 0.4,
      peakR: 0.6,
      rmsL: 0.2,
      rmsR: 0.3,
      underruns: 0,
      headless: false,
      strips: [],
      loudness: {},
      outputRate: 48_000,
      outputChannels: 2,
    }
    const telemetry = vi.fn(async () => sample)
    const audioBridge: AudioBridge = {
      setMonitor: vi.fn(),
      telemetry,
    }

    const gotA: AudioTelemetry[] = []
    const gotB: AudioTelemetry[] = []
    const unsubA = subscribeNativeAudioTelemetry(audioBridge, (t) => gotA.push(t), 50)
    const unsubB = subscribeNativeAudioTelemetry(audioBridge, (t) => gotB.push(t), 33)

    await vi.advanceTimersByTimeAsync(0)
    expect(telemetry).toHaveBeenCalledTimes(1)
    expect(gotA).toHaveLength(1)
    expect(gotB).toHaveLength(1)

    await vi.advanceTimersByTimeAsync(33)
    expect(telemetry).toHaveBeenCalledTimes(2)
    expect(gotA).toHaveLength(2)
    expect(gotB).toHaveLength(2)

    unsubA()
    unsubB()
    await vi.advanceTimersByTimeAsync(200)
    expect(telemetry).toHaveBeenCalledTimes(2)
  })
})
