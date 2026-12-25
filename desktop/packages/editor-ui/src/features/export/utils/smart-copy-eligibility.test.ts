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

  it('handles caption text items (textRole: caption) via isExportSubtitleItem (AUD-03)', () => {
    const captionText = {
      id: 'cap-text-1',
      type: 'text',
      textRole: 'caption',
      trackId: 'track-2',
      from: 0,
      durationInFrames: 120,
      label: 'Caption',
      text: 'Hello',
    } as unknown as TimelineItem

    const withBurn = assessSmartCopyEligibility({
      settings: {
        codec: 'avc',
        container: 'mp4',
        mode: 'video',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        fps: 30,
        videoBitrate: 8_000_000,
        audioBitrate: 192_000,
        audioCodec: 'aac',
        subtitleMode: 'burn',
        smartCopy: true,
      },
      tracks: [track, captionTrack],
      items: [clip, captionText],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      inPoint: null,
      outPoint: null,
      source,
      colorManaged: false,
    })
    expect(withBurn.eligible).toBe(false)

    const withOff = assessSmartCopyEligibility({
      settings: {
        codec: 'avc',
        container: 'mp4',
        mode: 'video',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        fps: 30,
        videoBitrate: 8_000_000,
        audioBitrate: 192_000,
        audioCodec: 'aac',
        subtitleMode: 'off',
        smartCopy: true,
      },
      tracks: [track, captionTrack],
      items: [clip, captionText],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      inPoint: null,
      outPoint: null,
      source,
      colorManaged: false,
    })
    expect(withOff.eligible).toBe(true)
  })

  it('rejects Smart Copy for active track DSP/plugins and visual layerStyles, trackMatte, masks, and 3D transforms (UX-09)', () => {
    const baseCtx = (): SmartCopyContext => ({
      settings: {
        codec: 'avc',
        container: 'mp4',
        mode: 'video',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        fps: 30,
        videoBitrate: 8_000_000,
        audioBitrate: 192_000,
        audioCodec: 'aac',
        subtitleMode: 'off',
        smartCopy: true,
      },
      tracks: [track],
      items: [clip],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      inPoint: null,
      outPoint: null,
      source,
      colorManaged: false,
    })

    expect(assessSmartCopyEligibility(baseCtx()).eligible).toBe(true)

    const trackWithDsp = {
      ...track,
      dsp: { bypass: false, voiceIsolation: { enabled: true, amount: 0.7 } },
    } as unknown as TimelineTrack
    expect(assessSmartCopyEligibility({ ...baseCtx(), tracks: [trackWithDsp] })).toMatchObject({
      eligible: false,
      reason: 'audio-processing',
    })

    const trackWithPlugin = {
      ...track,
      plugins: [{ id: 'p1', bypassed: false }],
    } as unknown as TimelineTrack
    expect(assessSmartCopyEligibility({ ...baseCtx(), tracks: [trackWithPlugin] })).toMatchObject({
      eligible: false,
      reason: 'audio-processing',
    })

    const clipWithStyle = {
      ...clip,
      layerStyles: [{ id: 's1', kind: 'dropShadow', enabled: true }],
    } as unknown as TimelineItem
    expect(assessSmartCopyEligibility({ ...baseCtx(), items: [clipWithStyle] })).toMatchObject({
      eligible: false,
      reason: 'visual-processing',
    })

    const clipWithMatte = {
      ...clip,
      trackMatte: { layerId: 'm1', mode: 'alpha' },
    } as unknown as TimelineItem
    expect(assessSmartCopyEligibility({ ...baseCtx(), items: [clipWithMatte] })).toMatchObject({
      eligible: false,
      reason: 'visual-processing',
    })

    const clipWithMask = {
      ...clip,
      masks: [{ id: 'mask-1' }],
    } as unknown as TimelineItem
    expect(assessSmartCopyEligibility({ ...baseCtx(), items: [clipWithMask] })).toMatchObject({
      eligible: false,
      reason: 'visual-processing',
    })

    const clipWith3d = {
      ...clip,
      transform3d: { is3d: true, position: [0, 0, 120] },
    } as unknown as TimelineItem
    expect(assessSmartCopyEligibility({ ...baseCtx(), items: [clipWith3d] })).toMatchObject({
      eligible: false,
      reason: 'visual-processing',
    })

    const disabledVideo = { ...clip, enabled: false } as unknown as TimelineItem
    expect(assessSmartCopyEligibility({ ...baseCtx(), items: [disabledVideo] })).toMatchObject({
      eligible: false,
      reason: 'timeline-layout',
    })

    const linkedVideo = { ...clip, linkedGroupId: 'grp-1' } as unknown as TimelineItem
    const disabledLinkedAudio = {
      id: 'aud-1',
      type: 'audio',
      trackId: 't-a',
      mediaId: 'm1',
      from: 0,
      durationInFrames: 180,
      sourceStart: 0,
      sourceEnd: 180,
      linkedGroupId: 'grp-1',
      enabled: false,
    } as unknown as TimelineItem
    const audioTrack = {
      id: 't-a',
      name: 'A1',
      kind: 'audio',
      visible: true,
      muted: false,
      solo: false,
      items: [disabledLinkedAudio],
    } as unknown as TimelineTrack
    expect(
      assessSmartCopyEligibility({
        ...baseCtx(),
        items: [linkedVideo, disabledLinkedAudio],
        tracks: [track, audioTrack],
      }),
    ).toMatchObject({
      eligible: false,
      reason: 'timeline-layout',
    })
  })
})
