import { afterEach, describe, expect, it, vi } from 'vitest'
import type { MediaTranscript, MediaTranscriptWord } from '@/types/storage'
import { makeTimelineAudioItem, makeTimelineVideoItem } from '../test-helpers'
import {
  buildTranscriptTokens,
  collectTranscriptPauses,
  findActiveTokenIndex,
  isTranscriptableItem,
  type TranscriptableItem,
} from './transcript-edit-model'
import { buildTranscriptClipboardItems } from './transcript-clipboard'
import { sourceSecondsToTimelineFrame } from './media-item-frames'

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

  it('excludes speedCurve clips, keeps duplicate 0-frame words, highlights 0-frame tokens, and handles RTL punctuation (DATA-42, DATA-44, DATA-48)', () => {
    const ramped = makeTimelineVideoItem({
      id: 'ramped',
      speedCurve: { keys: [{ frame: 0, speed: 0.5 }, { frame: 60, speed: 2 }] },
    })
    expect(isTranscriptableItem(ramped)).toBe(false)

    // Two fast identical words rounding to the same 0-frame point at 23.976fps.
    const fastWords: MediaTranscriptWord[] = [
      { text: 'a', start: 0.001, end: 0.004 },
      { text: 'a', start: 0.005, end: 0.008 },
      { text: 'مرحبا؟', start: 0.5, end: 0.8 },
      { text: 'نعم', start: 0.9, end: 1.2 },
    ]
    const clip = makeTimelineVideoItem({
      id: 'clip-fast',
      durationInFrames: 60,
      sourceStart: 0,
      sourceEnd: 60,
      sourceFps: 23.976,
    })
    const tokens = buildTranscriptTokens(
      [clip, ramped],
      { 'media-1': transcript('media-1', fastWords) },
      23.976,
    )
    expect(tokens).toHaveLength(4)
    expect(tokens[0]?.text).toBe('a')
    expect(tokens[1]?.text).toBe('a')
    expect(tokens[0]?.startFrame).toBe(tokens[0]?.endFrame)
    expect(findActiveTokenIndex(tokens, tokens[0]!.startFrame)).toBe(0)
    // Arabic question mark ends sentence.
    expect(tokens[2]?.sentenceIndex).toBe(0)
    expect(tokens[3]?.sentenceIndex).toBe(1)
  })

  it('maps 29.97fps rational time without double rounding (DATA-41)', () => {
    // At 30000/1001 fps, 1001 frames = 33.400033...s; 10.01s = exactly 300 frames.
    const clip = makeTimelineVideoItem({
      id: 'ntsc',
      from: 0,
      durationInFrames: 600,
      sourceStart: 0,
      sourceEnd: 600,
      sourceFps: 29.97,
    })
    expect(sourceSecondsToTimelineFrame(clip, 10.01, 29.97)).toBe(300)
  })

  it('inverts speed ramps through clipSourcePosition instead of average speed', () => {
    // 60 timeline frames at 30fps starting at frame 100 with sourceStart=30:
    // linear speed ramp from 0.5x at frame 0 to 2.5x at frame 60 (area = 90 source frames -> sourceEnd 120).
    // At clip frame 30 (midpoint), speed is 1.5x, area = 30 * (0.5 + 1.5) / 2 = 30 source frames -> source frame 60 (2.0s).
    // Average speed (1.5x) would wrongly place 2.0s (30 source frames past start) at clip frame 20 (timeline 120)!
    const ramped = makeTimelineVideoItem({
      id: 'ramp',
      from: 100,
      durationInFrames: 60,
      sourceStart: 30,
      sourceEnd: undefined,
      sourceFps: 30,
      speed: 1.5,
      speedCurve: {
        keys: [
          { frame: 0, speed: 0.5 },
          { frame: 60, speed: 2.5 },
        ],
      },
    })
    expect(sourceSecondsToTimelineFrame(ramped, 2.0, 30)).toBe(130)
    // Out-of-bounds source seconds fall strictly outside [from, from + duration).
    expect(sourceSecondsToTimelineFrame(ramped, 0.5, 30)).toBe(99)
    expect(sourceSecondsToTimelineFrame(ramped, 5.0, 30)).toBe(160)
  })

  it('computes companion source ranges via companion timing delta in buildTranscriptClipboardItems (DATA-40, DATA-42)', () => {
    const video = makeTimelineVideoItem({
      id: 'v1',
      from: 100,
      durationInFrames: 120,
      sourceStart: 0,
      sourceEnd: 120,
      sourceFps: 30,
      linkedGroupId: 'grp-1',
    })
    // Linked audio from a different media / offset (L-cut starting at frame 90 with sourceStart=300).
    const audio = makeTimelineAudioItem({
      id: 'a1',
      mediaId: 'media-ext-audio',
      from: 90,
      durationInFrames: 150,
      sourceStart: 300,
      sourceEnd: 450,
      sourceFps: 30,
      linkedGroupId: 'grp-1',
    })
    const slice = [
      {
        key: 'v1:0',
        itemId: 'v1',
        mediaId: 'media-1',
        text: 'hello',
        sourceStart: 1,
        sourceEnd: 2,
        startFrame: 130,
        endFrame: 160,
        sentenceIndex: 0,
      },
    ]
    const clones = buildTranscriptClipboardItems(slice, { v1: video, a1: audio }, 30)
    expect(clones).toHaveLength(2)
    const clonedVideo = clones.find((c) => c.type === 'video')!
    const clonedAudio = clones.find((c) => c.type === 'audio')!
    expect(clonedVideo).toMatchObject({ from: 130, durationInFrames: 30, sourceStart: 30, sourceEnd: 60 })
    // Audio offset from a1.from (90) to slice start (130) is +40 frames -> sourceStart = 300 + 40 = 340!
    expect(clonedAudio).toMatchObject({
      from: 130,
      durationInFrames: 30,
      sourceStart: 340,
      sourceEnd: 370,
      mediaId: 'media-ext-audio',
    })
    expect(clonedVideo.linkedGroupId).toBe(clonedAudio.linkedGroupId)
  })
})
