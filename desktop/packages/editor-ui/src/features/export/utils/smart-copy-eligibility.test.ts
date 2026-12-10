import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { ClientExportSettings } from '../deps/renderer'

const getMediaFileById = vi.fn(async () => new Blob([new Uint8Array(16)], { type: 'video/mp4' }))

vi.mock('../deps/media-library', () => ({
  getMediaFileById: (...args: unknown[]) => getMediaFileById(...(args as [])),
  getMediaMetadataById: () => undefined,
}))

const { assessSmartCopyEligibility, trySmartCopyExport } = await import('./smart-copy')
type SmartCopyContext = Parameters<typeof assessSmartCopyEligibility>[0]

const source = {
  id: 'media-1',
  fileName: 'clip.mp4',
  mimeType: 'video/mp4',
  width: 1920,
  height: 1080,
  fps: 30,
  duration: 10,
  codec: 'h264',
} as MediaMetadata

const track = {
  id: 'track-1',
  name: 'V1',
  height: 72,
  locked: false,
  visible: true,
  muted: false,
  solo: false,
  order: 0,
  items: [],
} as TimelineTrack

const clip = {
  id: 'clip-1',
  type: 'video',
  trackId: 'track-1',
  mediaId: 'media-1',
  from: 0,
  durationInFrames: 300,
  label: 'clip.mp4',
} as TimelineItem

const captionTrack = { ...track, id: 'track-2', name: 'Captions', order: 1 } as TimelineTrack

const caption = {
  id: 'caption-1',
  type: 'subtitle',
  trackId: 'track-2',
  from: 0,
  durationInFrames: 300,
  label: 'Captions',
  source: { type: 'subtitle-import', mediaId: 'srt-1' },
  cues: [{ id: 'cue-1', startSeconds: 0, endSeconds: 2, text: 'Hello' }],
  color: '#ffffff',
} as unknown as TimelineItem

const settings = {
  mode: 'video',
  codec: 'avc',
  container: 'mp4',
  quality: 'high',
  resolution: { width: 1920, height: 1080 },
  smartCopy: true,
} as ClientExportSettings

function context(
  colorManaged: boolean,
  items: TimelineItem[] = [clip],
  subtitleMode?: ClientExportSettings['subtitleMode'],
): SmartCopyContext {
  return {
    settings: { ...settings, subtitleMode },
    tracks: [track, captionTrack],
    items,
    transitions: [],
    keyframes: [],
    fps: 30,
    width: 1920,
    height: 1080,
    inPoint: null,
    outPoint: null,
    source,
    colorManaged,
  }
}

describe('smart copy of a colour-managed project', () => {
  beforeEach(() => getMediaFileById.mockClear())

  it('copies an untouched clip when the project is not colour-managed', () => {
    expect(assessSmartCopyEligibility(context(false))).toMatchObject({
      eligible: true,
      reason: 'eligible',
    })
  })

  it('renders instead of copying when the project is colour-managed', () => {
    expect(assessSmartCopyEligibility(context(true))).toMatchObject({
      eligible: false,
      reason: 'color-managed',
    })
  })

  it('never reads the source file for a colour-managed export or queue job', async () => {
    const controller = new AbortController()
    const outcome = await trySmartCopyExport(context(true), controller.signal, () => {})
    expect(outcome.result).toBeUndefined()
    expect(outcome.assessment.reason).toBe('color-managed')
    expect(getMediaFileById).not.toHaveBeenCalled()
  })
})

describe('smart copy of a timeline with subtitle items', () => {
  beforeEach(() => getMediaFileById.mockClear())

  it('renders when the captions are burned in, since the copied stream has none', () => {
    for (const mode of ['burn', undefined] as const) {
      expect(assessSmartCopyEligibility(context(false, [clip, caption], mode))).toMatchObject({
        eligible: false,
        reason: 'timeline-layout',
      })
    }
  })

  it('renders when the captions go to a sidecar file, which only a render writes', () => {
    expect(assessSmartCopyEligibility(context(false, [clip, caption], 'sidecar'))).toMatchObject({
      eligible: false,
      reason: 'timeline-layout',
    })
  })

  it('copies when the export leaves the captions out entirely', () => {
    expect(assessSmartCopyEligibility(context(false, [clip, caption], 'off'))).toMatchObject({
      eligible: true,
      reason: 'eligible',
    })
  })

  it('renders a clip with any other layer on top', () => {
    const title = { ...clip, id: 'title-1', type: 'text', trackId: 'track-2', text: 'Title' } as unknown as TimelineItem
    expect(assessSmartCopyEligibility(context(false, [clip, title], 'off'))).toMatchObject({
      eligible: false,
      reason: 'timeline-layout',
    })
  })
})
