import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { usePlaybackStore } from '@/shared/state/playback'
import { subscribeThrottledFrame } from './use-throttled-frame'

function resetPlayback() {
  usePlaybackStore.setState({
    currentFrame: 0,
    currentFrameEpoch: 0,
    previewFrame: null,
    previewFrameEpoch: 0,
    frameUpdateEpoch: 0,
    previewItemId: null,
    isPlaying: false,
  })
}

describe('subscribeThrottledFrame', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    resetPlayback()
  })

  afterEach(() => {
    vi.useRealTimers()
    resetPlayback()
  })

  it('applies an immediate paused setCurrentFrame seek even within throttleMs of a stale hover previewFrame', () => {
    const scrubFrames: number[] = []
    const playheadOnlyFrames: number[] = []

    const unsubScrub = subscribeThrottledFrame((f) => scrubFrames.push(f), {
      updateDuringScrub: true,
      throttleMs: 100,
    })
    const unsubPlayhead = subscribeThrottledFrame((f) => playheadOnlyFrames.push(f), {
      updateDuringScrub: false,
      throttleMs: 100,
    })

    try {
      vi.advanceTimersByTime(150)
      usePlaybackStore.getState().setPreviewFrame(119, 'v1')
      expect(scrubFrames).toEqual([0, 119])
      expect(playheadOnlyFrames).toEqual([0])

      vi.advanceTimersByTime(20)
      usePlaybackStore.getState().setCurrentFrame(5)

      expect(scrubFrames).toEqual([0, 119, 5])
      expect(playheadOnlyFrames).toEqual([0, 5])
    } finally {
      unsubScrub()
      unsubPlayhead()
    }
  })

  it('keeps updateDuringScrub:false quiet during setScrubFrame drags and syncs once on release', () => {
    const playheadOnlyFrames: number[] = []
    const unsub = subscribeThrottledFrame((f) => playheadOnlyFrames.push(f), {
      updateDuringScrub: false,
      throttleMs: 100,
    })

    try {
      expect(playheadOnlyFrames).toEqual([0])
      playheadOnlyFrames.length = 0

      for (const f of [10, 15, 22, 31, 45]) {
        vi.advanceTimersByTime(16)
        usePlaybackStore.getState().setScrubFrame(f)
      }
      expect(playheadOnlyFrames).toEqual([])

      usePlaybackStore.getState().setPreviewFrame(null)
      expect(playheadOnlyFrames).toEqual([45])

      playheadOnlyFrames.length = 0
      for (const f of [50, 60, 72]) {
        vi.advanceTimersByTime(16)
        usePlaybackStore.getState().setScrubFrame(f)
      }
      expect(playheadOnlyFrames).toEqual([])

      usePlaybackStore.getState().finishScrub(72)
      expect(playheadOnlyFrames).toEqual([72])
    } finally {
      unsub()
    }
  })

  it('flushes the trailing scrub preview frame after throttleMs so final hover positions are never dropped', () => {
    const frames: number[] = []
    const unsub = subscribeThrottledFrame((f) => frames.push(f), {
      updateDuringScrub: true,
      throttleMs: 100,
    })

    try {
      vi.advanceTimersByTime(150)
      usePlaybackStore.getState().setPreviewFrame(40, 'v0')
      expect(frames.at(-1)).toBe(40)

      vi.advanceTimersByTime(20)
      usePlaybackStore.getState().setPreviewFrame(75, 'v1')
      expect(frames.at(-1)).toBe(40)

      vi.advanceTimersByTime(85)
      expect(frames.at(-1)).toBe(75)
    } finally {
      unsub()
    }
  })

  it('stays quiet during playback when updateDuringPlayback is false and syncs immediately on pause', () => {
    const frames: number[] = []
    const unsub = subscribeThrottledFrame((f) => frames.push(f), {
      updateDuringPlayback: false,
      updateDuringScrub: false,
    })

    try {
      frames.length = 0
      usePlaybackStore.setState({ isPlaying: true })
      usePlaybackStore.getState().setCurrentFrame(12)
      usePlaybackStore.getState().setCurrentFrame(24)
      expect(frames).toEqual([])

      usePlaybackStore.getState().pause()
      expect(frames).toEqual([24])
    } finally {
      unsub()
    }
  })
})
