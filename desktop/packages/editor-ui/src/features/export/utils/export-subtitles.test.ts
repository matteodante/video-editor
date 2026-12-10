import { afterEach, describe, expect, it, vi } from 'vitest'
import type { CompositionInputProps } from '@/types/export'
import {
  prepareSubtitleExport,
  SUBTITLE_EXPORT_MODES,
  withoutSubtitleItems,
  writeSubtitleSidecar,
} from './export-subtitles'

/** 30 fps: generated captions at 1 s, an imported file at 4 s, and a title that is not a caption. */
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

  it('off burns nothing and writes nothing', () => {
    const c = composition()
    expect(prepareSubtitleExport('off', c)).toEqual({ omitFromVideo: true, sidecarCues: null })
    expect(itemIds(c)).toEqual(['title'])
  })

  it('burn keeps every caption in the picture and writes nothing', () => {
    for (const mode of ['burn', undefined] as const) {
      const c = composition()
      expect(prepareSubtitleExport(mode, c)).toEqual({ omitFromVideo: false, sidecarCues: null })
      expect(itemIds(c)).toEqual(['generated', 'imported', 'title'])
    }
  })

  it('sidecar writes generated and imported captions in export seconds and burns none', () => {
    const c = composition()
    expect(prepareSubtitleExport('sidecar', c)).toEqual({
      omitFromVideo: true,
      sidecarCues: [
        { start: 1, end: 2, text: 'Generated' },
        { start: 4.5, end: 5.5, text: 'Imported' },
      ],
    })
    expect(itemIds(c)).toEqual(['title'])
  })

  it('leaves every subtitle item out of a native payload, whatever made it', () => {
    const transcript = { id: 's1', type: 'subtitle', source: { type: 'transcript', clipId: 'c1' } }
    const imported = { id: 's2', type: 'subtitle', source: { type: 'subtitle-import', fileName: 'a.srt' } }
    const text = { id: 't1', type: 'text' }
    expect(withoutSubtitleItems([transcript, imported, text])).toEqual([text])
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
