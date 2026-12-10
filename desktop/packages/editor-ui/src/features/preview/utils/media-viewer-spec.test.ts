import { describe, expect, it } from 'vitest'
import { buildMediaViewerSpec, fitViewerRenderSize, mediaSourceFrames } from './media-viewer-spec'

describe('fitViewerRenderSize', () => {
  it('fits the box to the source aspect ratio', () => {
    expect(fitViewerRenderSize({ width: 3840, height: 2160 }, { width: 1280, height: 1280 })).toEqual({ width: 1280, height: 720 })
    expect(fitViewerRenderSize({ width: 3840, height: 2160 }, { width: 2000, height: 600 })).toEqual({ width: 1067, height: 600 })
  })

  it('never renders above the source size', () => {
    expect(fitViewerRenderSize({ width: 256, height: 144 }, { width: 2560, height: 1440 })).toEqual({ width: 256, height: 144 })
  })

  it('keeps at least two pixels per side for a collapsed box', () => {
    expect(fitViewerRenderSize({ width: 1920, height: 1080 }, { width: 0, height: 0 })).toEqual({ width: 2, height: 2 })
  })
})

describe('buildMediaViewerSpec', () => {
  const media = {
    id: 'm1',
    storageType: 'path' as const,
    filePath: '/media/clip.mp4',
    fileName: 'clip.mp4',
    duration: 10,
    fps: 29.97,
    width: 3840,
    height: 2160,
    audioCodec: 'aac',
  }

  it('describes a linked file with its exact rate, frame count and fitted render size', () => {
    expect(buildMediaViewerSpec(media, null, { width: 1920, height: 1080 })).toEqual({
      mediaId: 'm1',
      path: '/media/clip.mp4',
      frames: 300,
      rate: { num: 30000, den: 1001 },
      width: 3840,
      height: 2160,
      hasAudio: true,
      renderWidth: 1920,
      renderHeight: 1080,
    })
  })

  it('resolves workspace media under the workspace root and reports a silent file', () => {
    const spec = buildMediaViewerSpec(
      { ...media, storageType: 'workspace', filePath: undefined, audioCodec: undefined },
      '/workspace/',
      { width: 640, height: 360 },
    )
    expect(spec?.path.startsWith('/workspace/')).toBe(true)
    expect(spec?.hasAudio).toBe(false)
  })

  it('returns null for media without a file on disk', () => {
    expect(buildMediaViewerSpec({ ...media, filePath: undefined }, null, { width: 10, height: 10 })).toBeNull()
  })

  it('counts source frames the way the Source Monitor does', () => {
    expect(mediaSourceFrames({ duration: 4.01, fps: 30 })).toBe(120)
    expect(mediaSourceFrames({ duration: 0, fps: 25 })).toBe(1)
  })
})
