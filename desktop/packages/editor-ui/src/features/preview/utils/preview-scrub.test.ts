import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { usePlaybackStore } from '@/shared/state/playback'
import { mainPreviewPlayback, type MainPreview } from '@/shared/state/preview-bridge/main-preview'
import { createPreviewTransportController } from '../components/video-preview'

describe('timeline scrub transport', () => {
  const seek = vi.fn()
  const controller = () => createPreviewTransportController({
    playback: { seek, play: vi.fn(), stop: vi.fn() },
    streamRate: { num: 30, den: 1 },
    totalFramesRef: { current: 200 },
    effectiveFpsRef: { current: 30 },
    setPlayingSync: vi.fn(),
  })
  let transport: ReturnType<typeof controller>
  let cleanup: () => void

  beforeEach(() => {
    vi.useFakeTimers()
    usePlaybackStore.setState(usePlaybackStore.getInitialState())
    transport = controller()
    cleanup = transport.init()
    seek.mockClear()
  })

  afterEach(() => {
    cleanup()
    vi.useRealTimers()
    usePlaybackStore.setState(usePlaybackStore.getInitialState())
  })

  it('lets a slow decode finish and then sends only the latest pointer position', () => {
    const { setScrubFrame } = usePlaybackStore.getState()
    for (const n of [160, 143, 125, 97]) setScrubFrame(n)
    expect(usePlaybackStore.getState().currentFrame).toBe(97)
    transport.notePresented(143)
    expect(seek.mock.calls).toEqual([[160]])
    transport.notePresented(160)
    expect(seek.mock.calls).toEqual([[160], [97]])
  })

  it('sends mouseup immediately and never replays pending moves after release', () => {
    const { setScrubFrame, finishScrub } = usePlaybackStore.getState()
    setScrubFrame(41)
    setScrubFrame(113)
    finishScrub(72)
    transport.notePresented(41)
    vi.runAllTimers()
    expect(seek.mock.calls).toEqual([[41], [72]])
  })

  it('commits the final queued position even without another mouse move', () => {
    const { setScrubFrame, finishScrub } = usePlaybackStore.getState()
    setScrubFrame(65)
    setScrubFrame(47)
    finishScrub(47)
    expect(seek.mock.calls).toEqual([[65], [47]])
  })

  it('recovers after a missing presentation and clears pending seeks on playback', () => {
    const { setScrubFrame, play } = usePlaybackStore.getState()
    setScrubFrame(120)
    setScrubFrame(100)
    vi.advanceTimersByTime(1000)
    setScrubFrame(90)
    play()
    transport.notePresented(100)
    vi.runAllTimers()
    expect(seek.mock.calls).toEqual([[120], [100]])
  })

  it('drops pending moves when disposed', () => {
    const { setScrubFrame } = usePlaybackStore.getState()
    setScrubFrame(8)
    setScrubFrame(31)
    cleanup()
    transport.notePresented(8)
    vi.runAllTimers()
    expect(seek.mock.calls).toEqual([[8]])
  })

  it('does not stall for 1 s when scrubbing past a mainPreview trim boundary', () => {
    cleanup()
    const rootSeek = vi.fn()
    const mainPreview: MainPreview = {
      id: 'nested',
      first: 100,
      end: 150,
      // Local [20, 70) maps to main [100, 150); anything before local 20 clamps to main 100.
      toMain: (local) => Math.max(100, Math.min(149, 80 + local)),
      toLocal: (main) => Math.max(0, Math.min(199, main - 80)),
    }
    const pinnedTransport = createPreviewTransportController({
      playback: mainPreviewPlayback({ seek: rootSeek, play: vi.fn(), stop: vi.fn() }, mainPreview),
      mainPreview,
      streamRate: { num: 30, den: 1 },
      totalFramesRef: { current: 200 },
      effectiveFpsRef: { current: 30 },
      setPlayingSync: vi.fn(),
    })
    cleanup = pinnedTransport.init()
    rootSeek.mockClear()

    const { setScrubFrame, setCurrentFrame } = usePlaybackStore.getState()
    // Start inside the trimmed window (local 40 -> main 120), then scrub past the trim start (local 10 -> main 100).
    setCurrentFrame(40)
    pinnedTransport.notePresented(40, 120)
    rootSeek.mockClear()

    // Scrub into the trimmed-out prefix (local 10 -> main 100), then keep dragging back inside (local 35 -> main 115).
    setScrubFrame(10)
    setScrubFrame(5)
    setScrubFrame(35)
    expect(rootSeek.mock.calls).toEqual([[100]])

    // Engine presents main frame 100 (which maps to local 20, NOT local 10).
    // Scrub controller compares in the same post-clamp domain and advances immediately without waiting 1000 ms!
    pinnedTransport.notePresented(mainPreview.toLocal(100), 100)
    expect(rootSeek.mock.calls).toEqual([[100], [115]])
  })
})
