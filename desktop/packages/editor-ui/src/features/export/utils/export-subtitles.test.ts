import { describe, expect, it } from 'vitest'
import {
  omitsTranscriptSubtitlesFromVideo,
  sidecarPathFor,
  SUBTITLE_EXPORT_MODES,
  withoutTranscriptSubtitleItems,
} from './export-subtitles'

describe('export subtitles', () => {
  it('offers only the modes the exporter writes', () => {
    expect(SUBTITLE_EXPORT_MODES).toEqual(['off', 'burn', 'sidecar'])
  })

  it('keeps transcript captions in the picture only when burning them in', () => {
    expect(omitsTranscriptSubtitlesFromVideo('burn')).toBe(false)
    expect(omitsTranscriptSubtitlesFromVideo(undefined)).toBe(false)
    expect(omitsTranscriptSubtitlesFromVideo('off')).toBe(true)
    expect(omitsTranscriptSubtitlesFromVideo('sidecar')).toBe(true)
  })

  it('drops only the subtitle items made from transcripts', () => {
    const transcript = { id: 's1', type: 'subtitle', source: { type: 'transcript', clipId: 'c1' } }
    const imported = { id: 's2', type: 'subtitle', source: { type: 'subtitle-import', fileName: 'a.srt' } }
    const text = { id: 't1', type: 'text' }
    expect(withoutTranscriptSubtitleItems([transcript, imported, text])).toEqual([imported, text])
  })

  it('names the sidecar after the video', () => {
    expect(sidecarPathFor('exports/clip.mp4')).toBe('exports/clip.srt')
    expect(sidecarPathFor('projects/p1/exports/my.cut.v2.mov')).toBe('projects/p1/exports/my.cut.v2.srt')
    expect(sidecarPathFor('exports.d/noext')).toBe('exports.d/noext.srt')
  })
})
