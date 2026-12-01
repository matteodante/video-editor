import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AudioBridge, AudioTelemetry } from '@editor/host-bridge'
import { getResolvedPlaybackFrame } from './frame-resolution'
import { subscribeNativeAudioTelemetry, usePlaybackStore } from './store'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'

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

    // Even when setCurrentFrame is called with the same frame, stale displayedFrame must clear.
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

    // Initial poll fires immediately once; both listeners receive the result.
    await vi.advanceTimersByTimeAsync(0)
    expect(telemetry).toHaveBeenCalledTimes(1)
    expect(gotA).toHaveLength(1)
    expect(gotB).toHaveLength(1)

    // Shortest interval (33ms) drives both subscribers with 1 IPC call per interval.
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
