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
      expect(scrubFrames.at(-1)).toBe(119)
      expect(playheadOnlyFrames.at(-1)).toBe(0)

      vi.advanceTimersByTime(20)
      usePlaybackStore.getState().setCurrentFrame(5)

      expect(scrubFrames.at(-1)).toBe(5)
      expect(playheadOnlyFrames.at(-1)).toBe(5)
    } finally {
      unsubScrub()
      unsubPlayhead()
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
