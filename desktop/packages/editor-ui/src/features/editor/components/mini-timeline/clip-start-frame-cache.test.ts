import { beforeEach, describe, expect, it, vi } from 'vitest'
import { computeFilmstripCanvasTiles } from '@/features/timeline/components/clip-filmstrip/filmstrip-canvas-geometry'
import {
  clearClipStartFrameCache,
  clipStartFrameRange,
  getExactClipStartFrameUrl,
  pickFallbackStartFrameIndex,
  resolveClipStartTileTimestamp,
} from './clip-start-frame-cache'

describe('clip start frame tile timestamp (#4)', () => {
  beforeEach(() => {
    clearClipStartFrameCache()
    vi.unstubAllGlobals()
  })

  it('requests the trimmed clip real start time instead of flooring up to 1 s earlier', async () => {
    const extractFilmstrip = vi.fn(async () => [
      { index: 0, timestamp: 0.85, url: 'file:///cache/frame_850.png', width: 160, height: 90 },
    ])
    vi.stubGlobal('window', { editorHost: { media: { extractFilmstrip } } })

    const url = await getExactClipStartFrameUrl('media-1', '/tmp/clip.mp4', 0.84, 10)
    expect(url).toBe('file:///cache/frame_850.png')
    expect(extractFilmstrip).toHaveBeenCalledTimes(1)
    expect(extractFilmstrip).toHaveBeenCalledWith(expect.stringMatching(/^media-1-/), '/tmp/clip.mp4', [0.85], 160, 90)

    // Subsequent call for the same quantized start hits cache without re-extracting
    const cached = await getExactClipStartFrameUrl('media-1', '/tmp/clip.mp4', 0.84, 10)
    expect(cached).toBe('file:///cache/frame_850.png')
    expect(extractFilmstrip).toHaveBeenCalledTimes(1)
  })

  it('separates concurrent relinks and revisions in the native directory and memory cache', async () => {
    const extractFilmstrip = vi.fn(async (key: string) => [{ url: `file:///${key}/frame.png` }])
    vi.stubGlobal('window', { editorHost: { media: { extractFilmstrip } } })
    const load = (path: string, revision = '') =>
      getExactClipStartFrameUrl('same-id', path, 0.23, 3, 0.24, revision)
    const [old, relinked] = await Promise.all([load('first.mp4'), load('second.mp4')])
    expect(old).not.toEqual(relinked)
    expect(await load('second.mp4')).toBe(relinked)
    expect(await load('second.mp4', 'updated')).not.toBe(relinked)
    expect(extractFilmstrip).toHaveBeenCalledTimes(3)
    expect(extractFilmstrip).toHaveBeenCalledWith(expect.any(String), 'second.mp4', [0.23], 160, 90)
  })

  it('keeps single-frame and near-EOF requests in the half-open mounted range', () => {
    expect(resolveClipStartTileTimestamp(1.217, 8, 1.25)).toBe(1.217)
    expect(resolveClipStartTileTimestamp(1.217, 8, 1.234)).toBe(1.217)
    expect(resolveClipStartTileTimestamp(1.217, 8, 1.251)).toBe(1.25)
    expect(resolveClipStartTileTimestamp(4.995, 5, 5)).toBe(4.995)
  })

  it('maps reverse, speed curves, and fractional source offsets like the timeline', () => {
    const clip = {
      id: 'clip', type: 'video', label: '', trackName: 'V1', from: 0, durationInFrames: 30,
      sourceStart: 60, sourceDuration: 600, sourceFps: 60, trimStartFrames: 0,
    } as const
    const reverse = clipStartFrameRange({ ...clip, isReversed: true, sourceEnd: 181 }, 30, 10, 60)
    expect(reverse.startSeconds).toBeCloseTo(3)
    expect(reverse.clipEndSeconds).toBeCloseTo(181 / 60)
    expect(clipStartFrameRange({ ...clip, isReversed: true, speed: 2 }, 30, 10, 60)
      .startSeconds).toBeCloseTo(3 - 1 / 60)
    const curve = clipStartFrameRange({
      ...clip, sourceFrameOffset: { num: 1, den: 2 },
      speedCurve: { keys: [{ frame: 0, speed: 1 }, { frame: 30, speed: 3 }] },
    }, 30, 10, 60)
    expect(curve.startSeconds).toBeCloseTo(1 + 1 / 120)
    expect(curve.clipEndSeconds).toBeCloseTo(3 + 1 / 120)
  })

  it('clamps start time safely below EOF and never rounds down before trimmed start', () => {
    expect(resolveClipStartTileTimestamp(5.0, 5.0)).toBeLessThan(5.0)
    expect(resolveClipStartTileTimestamp(0.75, 5.0)).toBe(0.75)
    // Tight trim 1.217s must round UP to 1.25s, never DOWN into 1.20s black leader
    expect(resolveClipStartTileTimestamp(1.217, 5.0)).toBe(1.25)
  })

  it('prefers in-clip cached frames over pre-trim cached frames in computeFilmstripCanvasTiles', () => {
    const preTrimBlack = { index: 1, timestamp: 1, bitmap: null, url: 'blob:1' } as never
    const inClipOrange = { index: 2, timestamp: 2, bitmap: null, url: 'blob:2' } as never
    const inClipLater = { index: 3, timestamp: 3, bitmap: null, url: 'blob:3' } as never
    const tiles = computeFilmstripCanvasTiles({
      frames: [preTrimBlack, inClipOrange, inClipLater],
      renderWidth: 200,
      visibleStartPx: 0,
      visibleEndPx: 200,
      tileWidth: 80,
      pixelsPerSecond: 100,
      effectiveStart: 1.45,
      effectiveEnd: 3.45,
      speed: 1,
      isReversed: false,
    })
    expect(tiles.length).toBeGreaterThan(0)
    expect(tiles[0]?.frame.index).toBe(2)
  })

  it('fallback 1-fps index stays inside trimmed clip rather than flooring before start', () => {
    expect(pickFallbackStartFrameIndex(0.8, 3.0, 10)).toBe(1)
    expect(pickFallbackStartFrameIndex(2.0, 4.0, 10)).toBe(2)
    expect(pickFallbackStartFrameIndex(0.4, 0.8, 10)).toBe(0)
  })
})
