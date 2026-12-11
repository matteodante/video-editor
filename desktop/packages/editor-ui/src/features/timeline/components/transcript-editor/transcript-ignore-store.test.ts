import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, SessionDelta } from '@editor/host-bridge'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
} from '../../test-helpers'
import { useItemsStore } from '../../stores/items-store'
import { useSessionStore } from '../../stores/session-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import { buildCanonicalProjectSnapshot } from '../../stores/session-projection'
import { clipRangesToItems, useTranscriptIgnoreStore } from '../../stores/transcript-ignore-store'
import { buildTranscriptTokens } from '../../utils/transcript-edit-model'

describe('transcript-ignore-store scoped delete marked (#39)', () => {
  const realDispatch = useSessionStore.getState().dispatchCommand

  beforeEach(() => {
    resetTimelineCompositionTestState()
    useSessionStore.getState().resetSession()
    useTranscriptIgnoreStore.getState().clear()
    useTimelineSettingsStore.setState({ fps: 30 })
  })

  afterEach(() => {
    vi.restoreAllMocks()
    useSessionStore.setState({ dispatchCommand: realDispatch })
  })

  it('commits marked deletions only to the clips shown in the panel, leaving other clips of the same media untouched', async () => {
    const clipShown = makeTimelineVideoItem({
      id: 'clip-shown',
      mediaId: 'media-1',
      from: 0,
      durationInFrames: 90,
      sourceStart: 0,
      sourceEnd: 90,
    }) as ReturnType<typeof makeTimelineVideoItem> & { mediaId: string }
    const clipUnrelated = makeTimelineVideoItem({
      id: 'clip-other',
      mediaId: 'media-1',
      from: 120,
      durationInFrames: 90,
      sourceStart: 0,
      sourceEnd: 90,
    })
    const clipLater = makeTimelineVideoItem({
      id: 'clip-later',
      mediaId: 'media-1',
      from: 240,
      durationInFrames: 90,
      sourceStart: 120,
      sourceEnd: 210,
    })

    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([clipShown, clipUnrelated, clipLater])
    installTestSessionBridge()
    useSessionStore.getState().markSessionOpened(buildCanonicalProjectSnapshot()!, 1)

    const dispatched: EditorCommand[] = []
    useSessionStore.setState({
      dispatchCommand: vi.fn(async (cmd: EditorCommand): Promise<SessionDelta> => {
        dispatched.push(cmd)
        return {
          revision: 2,
          command: cmd.op,
          compositionId: null,
          changes: ['items'],
          affectedItemIds: ['clip-shown'],
          affectedFrameRanges: [],
        }
      }),
    })

    // Mark a range inside clipShown (1..2 s) and another inside clipLater (5..6 s).
    useTranscriptIgnoreStore.getState().ignore({
      'media-1': [
        { start: 1, end: 2 },
        { start: 5, end: 6 },
      ],
    })

    // Scoped helper only counts marks overlapping the shown clip.
    expect(clipRangesToItems(useTranscriptIgnoreStore.getState().ranges, [clipShown], 30)).toEqual({
      'media-1': [{ start: 1, end: 2 }],
    })

    // Commit scoped strictly to ['clip-shown'].
    const result = await useTranscriptIgnoreStore.getState().commit(['clip-shown'])

    expect(result).toMatchObject({ cutClipCount: 1, removedRangeCount: 1, error: null })
    expect(dispatched).toEqual([
      {
        op: 'deleteSourceRanges',
        item_id: 'clip-shown',
        ranges: [{ start: 1, end: 2 }],
        ripple_track_ids: ['track-v1'],
      },
    ])
    // The range belonging to clipLater remains marked; clipShown's mark was cleared.
    expect(useTranscriptIgnoreStore.getState().ranges).toEqual({
      'media-1': [{ start: 5, end: 6 }],
    })
  })
})

describe('buildTranscriptTokens CJK sentence splitting (#45)', () => {
  it('advances sentenceIndex on CJK full-width sentence punctuation', () => {
    const clip = makeTimelineVideoItem({
      id: 'cjk-clip',
      mediaId: 'm-cjk',
      from: 0,
      durationInFrames: 90,
      sourceStart: 0,
      sourceEnd: 90,
    })
    const tokens = buildTranscriptTokens(
      [clip],
      {
        'm-cjk': {
          id: 'm-cjk',
          mediaId: 'm-cjk',
          model: 'whisper-base',
          language: 'zh',
          text: '你好。世界！好吗？',
          createdAt: 0,
          updatedAt: 0,
          segments: [
            {
              text: '你好。世界！好吗？',
              start: 0,
              end: 3,
              words: [
                { text: '你', start: 0.0, end: 0.3 },
                { text: '好。', start: 0.3, end: 0.6 },
                { text: '世', start: 0.8, end: 1.1 },
                { text: '界！', start: 1.1, end: 1.4 },
                { text: '好', start: 1.6, end: 2.0 },
                { text: '吗？', start: 2.0, end: 2.4 },
              ],
            },
          ],
        },
      },
      30,
    )
    expect(tokens.map((t) => [t.text, t.sentenceIndex])).toEqual([
      ['你', 0],
      ['好。', 0],
      ['世', 1],
      ['界！', 1],
      ['好', 2],
      ['吗？', 2],
    ])
  })
})
