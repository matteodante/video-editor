import { afterEach, describe, expect, it, vi } from 'vitest'
import type { CompositionInputProps } from '@/types/export'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { appendVirtualTranscriptCaptionTrack } from '@/features/media-library/utils/caption-items'
import { buildSubtitleCues } from '@/infrastructure/export/embedded-subtitle-export'
import {
  detectTranscriptSubtitles,
  prepareSubtitleExport,
  SUBTITLE_EXPORT_MODES,
  withoutSubtitleItems,
  writeSubtitleSidecar,
} from './export-subtitles'

/** 30 fps: generated captions at 1 s, caption text at 2.5 s, an imported file at 4 s, and a plain title. */
function composition(): CompositionInputProps {
  return {
    fps: 30,
    durationInFrames: 300,
    tracks: [
      {
        id: 'captions',
        items: [
          {
            id: 'generated',
            type: 'subtitle',
            trackId: 'captions',
            from: 30,
            durationInFrames: 60,
            source: { type: 'transcript', clipId: 'clip' },
            cues: [{ id: 'g1', startSeconds: 0, endSeconds: 1, text: 'Generated' }],
          },
          {
            id: 'caption-text',
            type: 'text',
            textRole: 'caption',
            trackId: 'captions',
            from: 75,
            durationInFrames: 30,
            text: 'Text caption',
          },
          {
            id: 'imported',
            type: 'subtitle',
            trackId: 'captions',
            from: 120,
            durationInFrames: 60,
            source: { type: 'subtitle-import', fileName: 'a.srt' },
            cues: [{ id: 'i1', startSeconds: 0.5, endSeconds: 1.5, text: 'Imported' }],
          },
          { id: 'title', type: 'text', trackId: 'captions', from: 0, durationInFrames: 30, text: 'Title' },
        ],
      },
    ],
  } as unknown as CompositionInputProps
}

const itemIds = (c: CompositionInputProps) => c.tracks.flatMap((t) => (t.items ?? []).map((i) => i.id))

describe('export subtitles', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('offers only the modes the exporter writes', () => {
    expect(SUBTITLE_EXPORT_MODES).toEqual(['off', 'burn', 'sidecar'])
  })

  it('off burns nothing and writes nothing, omitting subtitle and textRole=caption items while keeping plain titles', () => {
    const c = composition()
    expect(prepareSubtitleExport('off', c)).toEqual({ omitFromVideo: true, sidecarCues: null })
    expect(itemIds(c)).toEqual(['title'])
  })

  it('burn keeps every caption in the picture and writes nothing', () => {
    for (const mode of ['burn', undefined] as const) {
      const c = composition()
      expect(prepareSubtitleExport(mode, c)).toEqual({ omitFromVideo: false, sidecarCues: null })
      expect(itemIds(c)).toEqual(['generated', 'caption-text', 'imported', 'title'])
    }
  })

  it('sidecar writes generated, caption-text, and imported captions in export seconds and burns none (#56)', () => {
    const c = composition()
    expect(prepareSubtitleExport('sidecar', c)).toEqual({
      omitFromVideo: true,
      sidecarCues: [
        { start: 1, end: 2, text: 'Generated' },
        { start: 2.5, end: 3.5, text: 'Text caption' },
        { start: 4.5, end: 5.5, text: 'Imported' },
      ],
    })
    expect(itemIds(c)).toEqual(['title'])
  })

  it('sidecar coalesces touching identical cues split across adjacent subtitle segments', () => {
    const c = {
      fps: 30,
      durationInFrames: 120,
      tracks: [
        {
          id: 'captions',
          items: [
            {
              id: 's1',
              originId: 'orig-1',
              type: 'subtitle',
              trackId: 'captions',
              from: 0,
              durationInFrames: 30,
              source: { type: 'transcript', clipId: 'clip' },
              cues: [{ id: 'c1', startSeconds: 0.5, endSeconds: 1.0, text: 'Split cue' }],
            },
            {
              id: 's2',
              originId: 'orig-1',
              type: 'subtitle',
              trackId: 'captions',
              from: 30,
              durationInFrames: 30,
              source: { type: 'transcript', clipId: 'clip' },
              cues: [
                { id: 'c1', startSeconds: 0, endSeconds: 0.5, text: 'Split cue' },
                { id: 'c2', startSeconds: 0.8, endSeconds: 1.0, text: 'Split cue' },
              ],
            },
          ],
        },
      ],
    } as unknown as CompositionInputProps
    expect(prepareSubtitleExport('sidecar', c).sidecarCues).toEqual([
      { start: 0.5, end: 1.5, text: 'Split cue' },
      { start: 1.8, end: 2.0, text: 'Split cue' },
    ])
  })

  it('sidecar keeps overlapping multi-track cues and independent adjacent subtitle files separate', () => {
    const c = {
      fps: 30,
      durationInFrames: 120,
      tracks: [
        {
          id: 'captions-1',
          items: [
            {
              id: 'a',
              type: 'subtitle',
              trackId: 'captions-1',
              from: 0,
              durationInFrames: 30,
              source: { type: 'subtitle-import', fileName: 'a.srt' },
              cues: [{ id: 'cue-1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }],
            },
            {
              id: 'a2',
              type: 'subtitle',
              trackId: 'captions-1',
              from: 30,
              durationInFrames: 30,
              source: { type: 'subtitle-import', fileName: 'a2.srt' },
              cues: [{ id: 'cue-1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }],
            },
          ],
        },
        {
          id: 'captions-2',
          items: [
            {
              id: 'b',
              type: 'subtitle',
              trackId: 'captions-2',
              from: 15,
              durationInFrames: 30,
              source: { type: 'subtitle-import', fileName: 'b.srt' },
              cues: [{ id: 'cue-1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }],
            },
          ],
        },
      ],
    } as unknown as CompositionInputProps
    expect(prepareSubtitleExport('sidecar', c).sidecarCues).toEqual([
      { start: 0, end: 1.0, text: 'Yes' },
      { start: 0.5, end: 1.5, text: 'Yes' },
      { start: 1.0, end: 2.0, text: 'Yes' },
    ])
  })

  it('leaves subtitle and textRole=caption items out of a native payload, keeping plain text titles (#56)', () => {
    const transcript = { id: 's1', type: 'subtitle', source: { type: 'transcript', clipId: 'c1' } }
    const imported = { id: 's2', type: 'subtitle', source: { type: 'subtitle-import', fileName: 'a.srt' } }
    const captionText = { id: 'c1', type: 'text', textRole: 'caption', text: 'Caption' }
    const text = { id: 't1', type: 'text', text: 'Title' }
    expect(withoutSubtitleItems([transcript, imported, captionText, text])).toEqual([text])
  })

  it('detects textRole=caption items alongside subtitle items (#56)', () => {
    const plainTitle = { id: 't1', type: 'text', text: 'Title' } as unknown as TimelineItem
    const captionText = { id: 'c1', type: 'text', textRole: 'caption', text: 'Cap' } as unknown as TimelineItem
    expect(detectTranscriptSubtitles([plainTitle])).toBe(false)
    expect(detectTranscriptSubtitles([plainTitle, captionText])).toBe(true)
  })

  it('skips disabled subtitle, caption-text, and transcript-bearing items across caption export helpers', () => {
    const disabledSubtitle = {
      id: 'sub-off',
      type: 'subtitle',
      trackId: 'captions',
      from: 0,
      durationInFrames: 60,
      enabled: false,
      source: { type: 'subtitle-import', fileName: 'a.srt' },
      cues: [{ id: 'c1', startSeconds: 0, endSeconds: 1, text: 'Disabled sub' }],
    } as unknown as TimelineItem
    const disabledCaptionText = {
      id: 'cap-off',
      type: 'text',
      textRole: 'caption',
      trackId: 'captions',
      from: 0,
      durationInFrames: 60,
      enabled: false,
      text: 'Disabled caption',
    } as unknown as TimelineItem
    const disabledVideo = {
      id: 'vid-off',
      type: 'video',
      trackId: 'v1',
      mediaId: 'm1',
      from: 0,
      durationInFrames: 60,
      sourceStart: 0,
      sourceEnd: 60,
      sourceFps: 30,
      enabled: false,
      transcriptCaptions: {
        type: 'transcript',
        enabled: true,
        mediaId: 'm1',
        cues: [{ id: 'tc1', startSeconds: 0, endSeconds: 1, text: 'Hidden transcript' }],
      },
    } as unknown as TimelineItem

    expect(detectTranscriptSubtitles([disabledSubtitle, disabledCaptionText, disabledVideo])).toBe(false)
    expect(
      buildSubtitleCues({
        fps: 30,
        durationInFrames: 120,
        tracks: [{ id: 'captions', visible: true, items: [disabledSubtitle, disabledCaptionText] }],
      } as unknown as CompositionInputProps),
    ).toEqual([])

    const virtualTracks = appendVirtualTranscriptCaptionTrack(
      [
        {
          id: 'v1',
          name: 'V1',
          kind: 'video',
          visible: true,
          muted: false,
          solo: false,
          locked: false,
          height: 60,
          order: 0,
          items: [disabledVideo],
        } as unknown as TimelineTrack,
      ],
      30,
      1920,
      1080,
    )
    expect(virtualTracks).toHaveLength(1)
  })

  it('writes the sidecar through the engine beside the video', async () => {
    const writeBeside = vi.fn(async () => '/exports/cut (2).srt')
    vi.stubGlobal('window', { editorHost: { captions: { writeBeside } } })
    const cues = [{ start: 1, end: 2, text: 'Generated' }]
    await expect(writeSubtitleSidecar(cues, '/exports/cut.mp4')).resolves.toBe('/exports/cut (2).srt')
    expect(writeBeside).toHaveBeenCalledWith(cues, '/exports/cut.mp4')
    await expect(writeSubtitleSidecar(cues, undefined)).rejects.toThrow('needs the desktop engine')
  })
})
