import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MediaTranscript } from '@/types/storage'
import { makeTimelineVideoItem, resetTimelineItemsTestState } from '../test-helpers'
import { useItemsStore } from '../stores/items-store'
import { analyzeSilenceForItems, DEFAULT_SILENCE_REMOVAL_SETTINGS } from './silence-removal-preview'

const media = vi.hoisted(() => ({
  getTranscript: vi.fn(),
  runMediaTranscriptionJob: vi.fn(),
  decode: vi.fn(),
}))

vi.mock('@/features/timeline/deps/media-transcription-service', () => ({
  mediaTranscriptionService: { getTranscript: media.getTranscript },
  runMediaTranscriptionJob: media.runMediaTranscriptionJob,
}))
vi.mock('@/features/timeline/deps/composition-runtime', () => ({
  getOrDecodeAudioSliceForPlayback: media.decode,
}))
vi.mock('@/features/timeline/deps/media-library-resolver', () => ({
  resolveMediaUrl: vi.fn(async () => 'blob:media'),
}))

function transcript(segments: MediaTranscript['segments']): MediaTranscript {
  return { id: 't', mediaId: 'media-1', model: 'whisper-base', text: '', segments, createdAt: 0, updatedAt: 0 }
}

const SPEECH = transcript([
  {
    text: 'Hi there. Next line',
    start: 0.6,
    end: 6.4,
    words: [
      { text: 'Hi', start: 0.6, end: 0.9 },
      { text: 'there.', start: 1.6, end: 2.0 },
      { text: 'Next', start: 4.3, end: 4.6 },
      { text: 'line', start: 6.0, end: 6.4 },
    ],
  },
])

/** The engine's pauses for each clip span, as `Transcript::pauses` would measure them. */
const ENGINE_PAUSES: Record<string, Array<{ start: number; end: number }>> = {
  '0-3': [{ start: 0, end: 0.6 }, { start: 0.9, end: 1.6 }, { start: 2.0, end: 3.0 }],
  '4-7': [{ start: 4.6, end: 6.0 }, { start: 6.4, end: 7.0 }],
}

const SPEECH_SETTINGS = {
  ...DEFAULT_SILENCE_REMOVAL_SETTINGS,
  mode: 'speech' as const,
  minSilenceMs: 500,
  paddingStartMs: 100,
  paddingEndMs: 200,
}

describe('silence removal in speech mode', () => {
  const pauses = vi.fn(async (_transcript: unknown, _minGap: number, span?: { start: number; end: number }) =>
    span ? (ENGINE_PAUSES[`${span.start}-${span.end}`] ?? []) : [],
  )

  beforeEach(() => {
    resetTimelineItemsTestState()
    vi.stubGlobal('window', { editorHost: { ai: { pauses } } })
    // Two clips of one media: source 0-3 s and source 4-7 s.
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'a', durationInFrames: 90, sourceStart: 0, sourceEnd: 90 }),
      makeTimelineVideoItem({ id: 'c', from: 120, durationInFrames: 90, sourceStart: 120, sourceEnd: 210 }),
    ])
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    vi.clearAllMocks()
  })

  it("cuts the engine's pauses inside each clip, minus the padding kept around speech but not at clip edges", async () => {
    media.getTranscript.mockResolvedValue(SPEECH)

    const result = await analyzeSilenceForItems(['a', 'c'], SPEECH_SETTINGS)

    expect(pauses).toHaveBeenCalledWith(expect.anything(), 0.5, { start: 0, end: 3 })
    expect(pauses).toHaveBeenCalledWith(expect.anything(), 0.5, { start: 4, end: 7 })
    const ranges = result.rangesByMediaId['media-1']!
    expect(ranges.map((range) => [range.start, range.end].map((s) => Number(s.toFixed(3))))).toEqual([
      [0, 0.4],
      [1, 1.4],
      [2.1, 3],
      [4.7, 5.8],
      [6.5, 7],
    ])
    expect(media.decode).not.toHaveBeenCalled()
  })

  it('cuts nothing from a transcript with no speech', async () => {
    media.getTranscript.mockResolvedValue(transcript([{ text: ' ', start: 0, end: 7 }]))

    const result = await analyzeSilenceForItems(['a', 'c'], SPEECH_SETTINGS)

    expect(result.analyzedMediaIds).toEqual(['media-1'])
    expect(result.rangesByMediaId).toEqual({})
    expect(pauses).not.toHaveBeenCalled()
  })

  it('reports the media as failed without the desktop engine', async () => {
    vi.stubGlobal('window', {})
    media.getTranscript.mockResolvedValue(SPEECH)

    await expect(analyzeSilenceForItems(['a', 'c'], SPEECH_SETTINGS)).rejects.toThrow()
  })
})
