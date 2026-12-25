import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  clearClipStartFrameCache,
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
    expect(extractFilmstrip).toHaveBeenCalledWith('media-1', '/tmp/clip.mp4', [0.85], 160, 90)

    // Subsequent call for the same quantized start hits cache without re-extracting
    const cached = await getExactClipStartFrameUrl('media-1', '/tmp/clip.mp4', 0.84, 10)
    expect(cached).toBe('file:///cache/frame_850.png')
    expect(extractFilmstrip).toHaveBeenCalledTimes(1)
  })

  it('clamps start time safely below EOF', () => {
    expect(resolveClipStartTileTimestamp(5.0, 5.0)).toBeLessThan(5.0)
    expect(resolveClipStartTileTimestamp(0.75, 5.0)).toBe(0.75)
  })

  it('fallback 1-fps index stays inside trimmed clip rather than flooring before start', () => {
    expect(pickFallbackStartFrameIndex(0.8, 3.0, 10)).toBe(1)
    expect(pickFallbackStartFrameIndex(2.0, 4.0, 10)).toBe(2)
    expect(pickFallbackStartFrameIndex(0.4, 0.8, 10)).toBe(0)
  })
})
