import { afterEach, describe, expect, it, vi } from 'vitest'
import type { MediaTranscript, MediaTranscriptWord } from '@/types/storage'
import { makeTimelineAudioItem, makeTimelineVideoItem } from '../test-helpers'
import {
  buildTranscriptTokens,
  collectTranscriptPauses,
  type TranscriptableItem,
} from './transcript-edit-model'

function transcript(mediaId: string, words: MediaTranscriptWord[]): MediaTranscript {
  return {
    id: mediaId,
    mediaId,
    model: 'whisper-base',
    text: words.map((word) => word.text).join(' '),
    segments: [{ text: '', start: words[0]?.start ?? 0, end: words.at(-1)?.end ?? 0, words }],
    createdAt: 0,
    updatedAt: 0,
  }
}

describe('collectTranscriptPauses', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it("asks the engine for each clip's pauses inside the span it plays and merges them per media", async () => {
    const pauses = vi.fn(async (_t: unknown, _min: number, span?: { start: number; end: number }) =>
      span?.start === 0 ? [{ start: 1, end: 2.5 }] : [{ start: 2, end: 2.8 }, { start: 4, end: 4.6 }],
    )
    vi.stubGlobal('window', { editorHost: { ai: { pauses } } })
    // A plays source 0-3 s, C plays 2-5 s; B's media has no transcript.
    const items = [
      makeTimelineVideoItem({ id: 'a', durationInFrames: 90, sourceStart: 0, sourceEnd: 90 }),
      makeTimelineVideoItem({ id: 'c', from: 120, durationInFrames: 90, sourceStart: 60, sourceEnd: 150 }),
      makeTimelineAudioItem({ id: 'b', mediaId: 'media-2', trackId: 'track-a1' }),
    ] as TranscriptableItem[]
    const transcripts = { 'media-1': transcript('media-1', [{ text: 'hi', start: 0.2, end: 0.6 }]) }

    const result = await collectTranscriptPauses(items, transcripts, 0.75, 30)

    expect(pauses).toHaveBeenCalledTimes(2)
    expect(pauses).toHaveBeenCalledWith(expect.anything(), 0.75, { start: 0, end: 3 })
    expect(pauses).toHaveBeenCalledWith(expect.anything(), 0.75, { start: 2, end: 5 })
    expect(result).toEqual({
      'media-1': [
        { start: 1, end: 2.8 },
        { start: 4, end: 4.6 },
      ],
    })
  })
})

describe('buildTranscriptTokens sentences', () => {
  it("numbers sentences as the engine splits them, and starts a new one at each clip", () => {
    const words: MediaTranscriptWord[] = [
      { text: 'Hello', start: 0.1, end: 0.3 },
      { text: 'world.', start: 0.4, end: 0.7 },
      { text: '“Yes!”', start: 0.9, end: 1.2 },
      { text: 'Fine', start: 1.4, end: 1.6 },
      { text: 'then', start: 1.7, end: 1.9 },
      { text: 'again', start: 2.2, end: 2.5 },
    ]
    const items = [
      makeTimelineVideoItem({ id: 'a', durationInFrames: 60, sourceStart: 0, sourceEnd: 60 }),
      makeTimelineVideoItem({ id: 'b', from: 60, durationInFrames: 30, sourceStart: 60, sourceEnd: 90 }),
    ]

    const tokens = buildTranscriptTokens(items, { 'media-1': transcript('media-1', words) }, 30)

    expect(tokens.map((token) => [token.text, token.sentenceIndex])).toEqual([
      ['Hello', 0],
      ['world.', 0],
      ['“Yes!”', 1],
      ['Fine', 2],
      ['then', 2],
      ['again', 3],
    ])
  })
})
