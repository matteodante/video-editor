import { describe, expect, it } from 'vitest'
import type { SubtitleSegmentItem, TextItem, TimelineItem } from '@/types/timeline'
import { makeTimelineTrack, makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { buildImportedCaptions, captionItemCues } from './caption-cues'

function captionText(id: string, from: number, durationInFrames: number, text: string, trackId = 't1'): TextItem {
  return {
    id,
    type: 'text',
    textRole: 'caption',
    trackId,
    from,
    durationInFrames,
    label: text,
    text,
    color: '#ffffff',
  }
}

function subtitle(
  id: string,
  from: number,
  durationInFrames: number,
  cues: SubtitleSegmentItem['cues'],
  trackId = 't1',
  originId?: string,
): SubtitleSegmentItem {
  return {
    id,
    type: 'subtitle',
    trackId,
    from,
    durationInFrames,
    label: id,
    source: { type: 'subtitle-import', fileName: 'a.srt', format: 'srt', importedAt: 0 },
    cues,
    color: '#ffffff',
    ...(originId ? { originId } : {}),
  }
}

const tracks = [
  makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 }),
  makeTimelineTrack({ id: 'hidden', name: 'V2', kind: 'video', order: 1, visible: false }),
]

describe('captionItemCues', () => {
  it('turns caption text items and subtitle cues into timeline-second cues sorted by start', () => {
    const items: TimelineItem[] = [
      subtitle('s1', 60, 90, [
        { id: 'a', startSeconds: 0.5, endSeconds: 1.5, text: 'second' },
        { id: 'b', startSeconds: 2, endSeconds: 2.5, text: 'third' },
      ]),
      captionText('c1', 0, 30, 'first'),
    ]

    expect(captionItemCues(items, tracks, 30)).toEqual([
      { start: 0, end: 1, text: 'first' },
      { start: 2.5, end: 3.5, text: 'second' },
      { start: 4, end: 4.5, text: 'third' },
    ])
  })

  it('cuts a subtitle cue at the end of its trimmed item and drops cues past it', () => {
    const items = [
      subtitle('s1', 30, 45, [
        { id: 'a', startSeconds: 1, endSeconds: 2, text: 'cut short' },
        { id: 'b', startSeconds: 1.6, endSeconds: 3, text: 'after the end' },
      ]),
    ]

    expect(captionItemCues(items, tracks, 30)).toEqual([{ start: 2, end: 2.5, text: 'cut short' }])
  })

  it('leaves out hidden tracks, empty text, and text that is not a caption', () => {
    const plainTitle: TextItem = { ...captionText('t', 0, 30, 'title'), textRole: undefined }
    const items: TimelineItem[] = [
      captionText('c1', 0, 30, 'on a hidden track', 'hidden'),
      captionText('c2', 30, 30, '   '),
      plainTitle,
      makeTimelineVideoItem({ id: 'v1', trackId: 't1' }),
    ]

    expect(captionItemCues(items, tracks, 30)).toEqual([])
  })

  it('coalesces touching identical cues split across adjacent subtitle segments while keeping separated repeats', () => {
    const items = [
      subtitle('s1', 0, 30, [{ id: 'c1', startSeconds: 0.5, endSeconds: 1.0, text: 'Split line' }], 't1', 'orig-1'),
      subtitle('s2', 30, 15, [{ id: 'c1', startSeconds: 0, endSeconds: 0.5, text: 'Split line' }], 't1', 'orig-1'),
      subtitle(
        's3',
        45,
        30,
        [
          { id: 'c1', startSeconds: 0, endSeconds: 0.4, text: 'Split line' },
          { id: 'c2', startSeconds: 0.8, endSeconds: 1.0, text: 'Split line' },
        ],
        't1',
        'orig-1',
      ),
    ]

    expect(captionItemCues(items, tracks, 30)).toEqual([
      { start: 0.5, end: 1.9, text: 'Split line' },
      { start: 2.3, end: 2.5, text: 'Split line' },
    ])
  })

  it('keeps distinct overlapping, multi-track, or independent adjacent subtitle files separate while coalescing split fragments', () => {
    const multiTracks = [
      makeTimelineTrack({ id: 't1', name: 'C1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 't2', name: 'C2', kind: 'video', order: 1 }),
    ]
    const items = [
      subtitle('a', 0, 30, [{ id: 'c1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }], 't1'),
      subtitle('b', 15, 30, [{ id: 'c1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }], 't2'),
    ]
    expect(captionItemCues(items, multiTracks, 30)).toEqual([
      { start: 0, end: 1.0, text: 'Yes' },
      { start: 0.5, end: 1.5, text: 'Yes' },
    ])

    // Two independent imported subtitle files adjacent on the same track without originId stay separate.
    const independentAdjacent = [
      subtitle('file-a', 0, 30, [{ id: 'cue-1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }], 't1'),
      subtitle('file-b', 30, 30, [{ id: 'cue-1', startSeconds: 0, endSeconds: 1.0, text: 'Yes' }], 't1'),
    ]
    expect(captionItemCues(independentAdjacent, multiTracks, 30)).toEqual([
      { start: 0, end: 1.0, text: 'Yes' },
      { start: 1.0, end: 2.0, text: 'Yes' },
    ])

    // Split cue across t1 still coalesces even when t2 carries an overlapping cue in the middle.
    const interleaved = [
      subtitle('s1', 0, 30, [{ id: 'c1', startSeconds: 0, endSeconds: 1.0, text: 'Hold' }], 't1', 'orig-hold'),
      subtitle('other', 15, 30, [{ id: 'x1', startSeconds: 0, endSeconds: 1.0, text: 'Other' }], 't2'),
      subtitle('s2', 30, 30, [{ id: 'c1', startSeconds: 0, endSeconds: 1.0, text: 'Hold' }], 't1', 'orig-hold'),
    ]
    expect(captionItemCues(interleaved, multiTracks, 30)).toEqual([
      { start: 0, end: 2.0, text: 'Hold' },
      { start: 0.5, end: 1.5, text: 'Other' },
    ])
  })
})

describe('buildImportedCaptions', () => {
  it('puts one subtitle item on a new track above every track, from the first cue to the last', () => {
    const built = buildImportedCaptions({
      file: {
        path: '/Volumes/SSD/clip0.ass',
        format: 'ass',
        cues: [
          { start: 1, end: 2.5, text: 'Hello' },
          { start: 3.2, end: 4, text: 'World' },
        ],
      },
      tracks,
      fps: 30,
      canvasWidth: 1920,
      canvasHeight: 1080,
    })

    expect(built).not.toBeNull()
    const { track, item } = built!
    expect(tracks.map((t) => t.id)).not.toContain(track.id)
    expect(track.order).toBeLessThan(0)
    expect(item).toMatchObject({
      type: 'subtitle',
      trackId: track.id,
      from: 30,
      durationInFrames: 90,
      label: 'clip0.ass',
      source: { type: 'subtitle-import', fileName: 'clip0.ass', format: 'ass' },
    })
    expect(item.cues.map(({ startSeconds, endSeconds, text }) => ({ startSeconds, endSeconds, text }))).toEqual([
      { startSeconds: 0, endSeconds: 1.5, text: 'Hello' },
      { startSeconds: expect.closeTo(2.2, 9), endSeconds: 3, text: 'World' },
    ])
  })

  it('keeps frames exact where seconds times fps lands just under a whole frame', () => {
    const built = buildImportedCaptions({
      file: { path: 'a.srt', format: 'srt', cues: [{ start: 0.7, end: 1.1, text: 'x' }] },
      tracks,
      fps: 30,
      canvasWidth: 1920,
      canvasHeight: 1080,
    })

    expect(built?.item).toMatchObject({ from: 21, durationInFrames: 12 })
  })

  it('builds nothing from a file whose cues have no text', () => {
    const built = buildImportedCaptions({
      file: { path: 'a.vtt', format: 'vtt', cues: [{ start: 0, end: 1, text: ' ' }] },
      tracks,
      fps: 30,
      canvasWidth: 1920,
      canvasHeight: 1080,
    })

    expect(built).toBeNull()
  })
})
