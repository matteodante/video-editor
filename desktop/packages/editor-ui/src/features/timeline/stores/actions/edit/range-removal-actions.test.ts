import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, SessionDelta } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { Transition } from '@/types/transition'
import type { TimelineItem } from '@/types/timeline'
import { useEditorStore } from '@/shared/state/editor'
import { onDomainEvent } from '@/shared/utils/domain-events'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
} from '../../../test-helpers'
import { useItemsStore } from '../../items-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useSessionStore } from '../../session-store'
import { useCompositionNavigationStore } from '../../composition-navigation-store'
import { buildCanonicalProjectSnapshot } from '../../session-projection'
import { cutSourceRanges, planSourceRangeCut } from './range-removal-actions'

const FPS = 30
/** The tracks `seed` creates, both sync-locked by default. */
const SYNC_TRACKS = ['track-v1', 'track-a1']

type DocItem = Record<string, unknown> & {
  id: string
  trackId: string
  from: number
  durationInFrames: number
  mediaId?: string
  sourceStart?: number
  sourceEnd?: number
}

/**
 * The engine's `deleteSourceRanges` (`commands/transcript.rs`) for forward 1x clips whose media runs at the timeline
 * rate: the named clip and the clips playing its media in sync are split around each range, last range first, and
 * the middle is ripple-deleted on its own track. A new piece carries what the engine keeps on the item: no display
 * keys (they live under the parent's id) and a link only on audio. Each other track in `ripple_track_ids` loses the
 * same frames: what lies inside goes, a piece across an edge is split there, and what follows moves left.
 */
function engineDeleteSourceRanges(items: DocItem[], cmd: Extract<EditorCommand, { op: 'deleteSourceRanges' }>) {
  const anchor = items.find((item) => item.id === cmd.item_id)
  if (!anchor) throw new Error(`unknown item ${cmd.item_id}`)
  const offset = (item: DocItem) => item.from - (item.sourceStart ?? 0)
  const group = items.filter(
    (item) =>
      item.mediaId === anchor.mediaId &&
      offset(item) === offset(anchor) &&
      item.from < anchor.from + anchor.durationInFrames &&
      item.from + item.durationInFrames > anchor.from,
  )
  const anchorSpans = cmd.ranges
    .map((range) => {
      const local = (seconds: number) => seconds * FPS - (anchor.sourceStart ?? 0)
      const k0 = Math.max(0, Math.floor(local(range.start) + 1e-6))
      const k1 = Math.min(anchor.durationInFrames, Math.ceil(local(range.end) - 1e-6))
      return [anchor.from + k0, anchor.from + k1] as const
    })
    .filter(([r0, r1]) => r1 > r0)
    .toSorted((a, b) => b[0] - a[0])
  const groupTracks = new Set(group.map((item) => item.trackId))
  const rippleTracks = (cmd.ripple_track_ids ?? []).filter((id) => !groupTracks.has(id))
  const affected: string[] = []
  const freshId = (base: string) => {
    let n = 1
    while (items.some((item) => item.id === `${base}~cut${n}`)) n += 1
    return `${base}~cut${n}`
  }
  for (const member of group) {
    const spans = cmd.ranges
      .map((range) => {
        const local = (seconds: number) => seconds * FPS - (member.sourceStart ?? 0)
        const k0 = Math.max(0, Math.floor(local(range.start) + 1e-6))
        const k1 = Math.min(member.durationInFrames, Math.ceil(local(range.end) - 1e-6))
        return [member.from + k0, member.from + k1] as const
      })
      .filter(([r0, r1]) => r1 > r0)
      .toSorted((a, b) => b[0] - a[0])
    for (const [r0, r1] of spans) {
      const end = member.from + member.durationInFrames
      const sourceStart = member.sourceStart ?? 0
      const { label: _l, src: _s, originId: _o, thumbnailUrl: _t, linkedGroupId, ...engineKeys } = member
      const right: DocItem = {
        ...engineKeys,
        ...(member.type === 'audio' && linkedGroupId ? { linkedGroupId } : {}),
        id: freshId(member.id),
        from: r1,
        durationInFrames: end - r1,
        sourceStart: sourceStart + (r1 - member.from),
        sourceEnd: sourceStart + (end - member.from),
      }
      member.durationInFrames = r0 - member.from
      member.sourceEnd = sourceStart + member.durationInFrames
      for (const other of items) {
        if (other.trackId === member.trackId && other.from >= r1) other.from -= r1 - r0
      }
      if (right.durationInFrames > 0) {
        right.from -= r1 - r0
        items.push(right)
        affected.push(right.id)
      }
      affected.push(member.id)
    }
  }
  for (const [r0, r1] of anchorSpans) {
    for (const item of items.filter((other) => rippleTracks.includes(other.trackId))) {
      const end = item.from + item.durationInFrames
      if (item.from >= r1) {
        item.from -= r1 - r0
      } else if (end > r0) {
        if (end > r1) items.push({ ...item, id: freshId(item.id), from: r0, durationInFrames: end - r1 })
        if (item.from < r0) item.durationInFrames = r0 - item.from
        else items.splice(items.indexOf(item), 1)
      }
      affected.push(item.id)
    }
  }
  return affected
}

function mirrorDeleteSourceRanges(
  options: { failOn?: string; breakages?: SessionDelta['transitionBreakages'] } = {},
): EditorCommand[] {
  const sent: EditorCommand[] = []
  const bridge = window.editorHost!.session!
  let revision = 100
  vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command) => {
    const cmd = typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command
    sent.push(cmd)
    if (cmd.op !== 'deleteSourceRanges') throw new Error(`unexpected ${cmd.op}`)
    if (cmd.item_id === options.failOn) throw new Error('no range falls inside the clip')
    const doc = JSON.parse(await bridge.projectJson()) as { timeline: { items: DocItem[] } }
    const affectedItemIds = engineDeleteSourceRanges(doc.timeline.items, cmd)
    await bridge.openWithJournal(JSON.stringify(doc), '')
    revision += 1
    const delta: SessionDelta = {
      revision,
      command: cmd.op,
      compositionId: null,
      changes: ['items'],
      affectedItemIds,
      affectedFrameRanges: [],
      ...(options.breakages ? { transitionBreakages: options.breakages } : {}),
    }
    return delta
  })
  return sent
}

function seed(items: TimelineItem[]) {
  useTimelineSettingsStore.setState({ fps: FPS })
  useItemsStore.getState().setTracks([
    makeTimelineTrack({ id: 'track-v1', name: 'V1', kind: 'video', order: 0 }),
    makeTimelineTrack({ id: 'track-a1', name: 'A1', kind: 'audio', order: 1 }),
  ])
  useItemsStore.getState().setItems(items)
  installTestSessionBridge()
  useSessionStore.getState().markSessionOpened(buildCanonicalProjectSnapshot()!, 1)
}

function timeline(trackId = 'track-v1') {
  return useItemsStore
    .getState()
    .items.filter((item) => item.trackId === trackId)
    .map((item) => ({
      from: item.from,
      duration: item.durationInFrames,
      sourceStart: 'sourceStart' in item ? item.sourceStart : undefined,
    }))
    .toSorted((a, b) => a.from - b.from)
}

// Clip A plays source 0-2 s at 0 s; clip B plays source 4-6 s at 2 s.
const CLIP_A = makeTimelineVideoItem({ id: 'a', from: 0, durationInFrames: 60, sourceStart: 0, sourceEnd: 60 })
const CLIP_B = makeTimelineVideoItem({ id: 'b', from: 60, durationInFrames: 60, sourceStart: 120, sourceEnd: 180 })
const realDispatch = useSessionStore.getState().dispatchCommand

describe('cutSourceRanges', () => {
  beforeEach(() => {
    resetTimelineCompositionTestState()
    useSessionStore.getState().resetSession()
    useEditorStore.setState({ linkedSelectionEnabled: true })
  })

  afterEach(() => {
    vi.restoreAllMocks()
    useSessionStore.setState({ dispatchCommand: realDispatch })
  })

  it('sends each clip the requested ranges it plays, one dispatch per clip, and the timeline follows', async () => {
    seed([CLIP_A, CLIP_B])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(
      ['a', 'b'],
      { 'media-1': [{ start: 0.5, end: 1 }, { start: 4.5, end: 5 }, { start: 10, end: 11 }] },
      'REMOVE_SILENCE',
    )

    expect(sent).toEqual([
      { op: 'deleteSourceRanges', item_id: 'a', ranges: [{ start: 0.5, end: 1 }], ripple_track_ids: SYNC_TRACKS },
      { op: 'deleteSourceRanges', item_id: 'b', ranges: [{ start: 4.5, end: 5 }], ripple_track_ids: SYNC_TRACKS },
    ])
    expect(result).toMatchObject({ cutClipCount: 2, removedRangeCount: 2, refusals: [], error: null })
    expect(result.newItemIds.toSorted()).toEqual(['a~cut1', 'b~cut1'])
    // The second dispatch re-projects the first clip's piece: its label and origin stay.
    const pieces = useItemsStore.getState().items
    expect(pieces.map((item) => item.label)).toEqual(['clip.mp4', 'clip.mp4', 'clip.mp4', 'clip.mp4'])
    expect(useItemsStore.getState().itemById['a~cut1']?.originId).toBe('a')
    expect(useItemsStore.getState().itemById['a']?.originId).toBe('a')
    expect(timeline()).toEqual([
      { from: 0, duration: 15, sourceStart: 0 },
      { from: 15, duration: 30, sourceStart: 30 },
      { from: 45, duration: 15, sourceStart: 120 },
      { from: 60, duration: 30, sourceStart: 150 },
    ])
    expect(useSessionStore.getState().getUndoLabel()).not.toBeNull()
  })

  it('cuts a linked audio and video pair with one dispatch on the audio clip', async () => {
    seed([
      makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'au', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
    ])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(['v', 'au'], { 'media-1': [{ start: 1, end: 2 }] }, 'REMOVE_TRANSCRIPT_SELECTION')

    expect(sent.map((cmd) => (cmd as { item_id: string }).item_id)).toEqual(['au'])
    expect(result).toMatchObject({ cutClipCount: 1, removedRangeCount: 1, error: null })
    const expected = [
      { from: 0, duration: 30, sourceStart: 0 },
      { from: 30, duration: 30, sourceStart: 60 },
    ]
    expect(timeline('track-v1')).toEqual(expected)
    expect(timeline('track-a1')).toEqual(expected)
    const { itemById } = useItemsStore.getState()
    expect(itemById['v~cut1']).toMatchObject({ label: 'clip.mp4', src: 'blob:video', linkedGroupId: 'g' })
    expect(itemById['au~cut1']).toMatchObject({ label: 'clip.wav', src: 'blob:audio', linkedGroupId: 'g' })
  })

  it('closes the cut on the other sync-locked tracks, and leaves a track whose sync lock is off', async () => {
    const title = { id: 't', type: 'text', trackId: 'track-v2', from: 60, durationInFrames: 30, label: 'Title', text: 'Hi' }
    seed([makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90 }), title as TimelineItem])
    const v2 = makeTimelineTrack({ id: 'track-v2', name: 'V2', kind: 'video', order: 2 })
    useItemsStore.getState().setTracks([...useItemsStore.getState().tracks, v2])
    const sent = mirrorDeleteSourceRanges()

    const cut = await cutSourceRanges(['v'], { 'media-1': [{ start: 0.5, end: 1 }] }, 'REMOVE_FILLER_WORDS')

    expect(cut).toMatchObject({ cutClipCount: 1, refusals: [], error: null })
    expect((sent[0] as { ripple_track_ids?: string[] }).ripple_track_ids).toEqual(['track-v1', 'track-a1', 'track-v2'])
    expect(timeline('track-v2')).toEqual([{ from: 45, duration: 30 }])

    useItemsStore.getState().setTracks(
      useItemsStore.getState().tracks.map((track) => (track.id === 'track-v2' ? { ...track, syncLock: false } : track)),
    )
    await cutSourceRanges(['v'], { 'media-1': [{ start: 0.2, end: 0.4 }] }, 'REMOVE_FILLER_WORDS')
    expect((sent[1] as { ripple_track_ids?: string[] }).ripple_track_ids).toEqual(['track-v1', 'track-a1'])
    expect(timeline('track-v2')).toEqual([{ from: 45, duration: 30 }])
  })

  it('refuses a cut that would split a keyframed item on another sync-locked track', async () => {
    const title = { id: 't', type: 'text', trackId: 'track-v2', from: 0, durationInFrames: 90, label: 'Title', text: 'Hi' }
    seed([makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90 }), title as TimelineItem])
    useItemsStore
      .getState()
      .setTracks([...useItemsStore.getState().tracks, makeTimelineTrack({ id: 'track-v2', name: 'V2', kind: 'video', order: 2 })])
    useKeyframesStore.getState().setKeyframes([
      { itemId: 't', properties: [{ property: 'opacity', keyframes: [{ id: 'k', frame: 0, value: 1 }] }] } as unknown as ItemKeyframes,
    ])
    const sent = mirrorDeleteSourceRanges()

    const refused = await cutSourceRanges(['v'], { 'media-1': [{ start: 0.5, end: 1 }] }, 'REMOVE_FILLER_WORDS')

    expect(refused.refusals).toEqual([{ kind: 'keyframes', names: ['Title'] }])
    expect(sent).toEqual([])
  })

  it('refuses a linked clip of other media on a track that keeps the cut frames', async () => {
    seed([
      makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'au', mediaId: 'media-2', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
    ])
    useItemsStore
      .getState()
      .setTracks(useItemsStore.getState().tracks.map((track) => (track.id === 'track-a1' ? { ...track, syncLock: false } : track)))
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(['v'], { 'media-1': [{ start: 1, end: 2 }] }, 'REMOVE_SILENCE')

    expect(result.refusals.map((refusal) => refusal.kind)).toContain('linkedClips')
    expect(result.refusals.find((refusal) => refusal.kind === 'linkedClips')?.names).toEqual(['clip.wav'])
    expect(sent).toEqual([])
  })

  it('takes a linked clip of other media, or generated captions of the clip, along on a sync-locked track', async () => {
    const caption = {
      id: 'cap',
      type: 'subtitle',
      trackId: 'track-c',
      from: 0,
      durationInFrames: 90,
      label: 'Transcript',
      mediaId: 'media-1',
      linkedGroupId: 'g',
      cues: [{ id: 'c0', startSeconds: 0, endSeconds: 3, text: 'Hello there' }],
      source: { type: 'transcript', mediaId: 'media-1', clipId: 'v' },
    }
    seed([
      makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'au', mediaId: 'media-2', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
      caption as unknown as TimelineItem,
    ])
    useItemsStore
      .getState()
      .setTracks([...useItemsStore.getState().tracks, makeTimelineTrack({ id: 'track-c', name: 'Captions', kind: 'video', order: -1 })])
    const sent = mirrorDeleteSourceRanges()

    expect(planSourceRangeCut(['v'], { 'media-1': [{ start: 1, end: 2 }] }).refusals).toEqual([])
    const cut = await cutSourceRanges(['v'], { 'media-1': [{ start: 1, end: 2 }] }, 'REMOVE_SILENCE')

    expect(cut).toMatchObject({ cutClipCount: 1, refusals: [], error: null })
    expect((sent[0] as { ripple_track_ids?: string[] }).ripple_track_ids).toEqual(['track-c', 'track-v1', 'track-a1'])
    const pieces = (trackId: string) => timeline(trackId).map(({ from, duration }) => ({ from, duration }))
    expect(pieces('track-c')).toEqual([
      { from: 0, duration: 30 },
      { from: 30, duration: 30 },
    ])
    expect(pieces('track-a1')).toEqual(pieces('track-v1'))
  })

  it('refuses keyframed clips, changing nothing', async () => {
    seed([CLIP_A, CLIP_B])
    useKeyframesStore.getState().setKeyframes([
      { itemId: 'a', properties: [{ property: 'opacity', keyframes: [{ id: 'k', frame: 0, value: 1 }] }] } as unknown as ItemKeyframes,
    ])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(['a', 'b'], { 'media-1': [{ start: 0.5, end: 1 }] }, 'REMOVE_SILENCE')

    expect(result.refusals.map((refusal) => refusal.kind)).toEqual(['keyframes'])
    expect(sent).toEqual([])
  })

  it('cuts clips with transitions and reports the ones the engine removed', async () => {
    seed([CLIP_A, CLIP_B])
    const crossfade = { id: 'x', leftClipId: 'a', rightClipId: 'b', trackId: 'track-v1', durationInFrames: 10 } as Transition
    useTransitionsStore.getState().setTransitions([crossfade])
    const breakage = {
      transitionId: 'x',
      reason: 'insufficient_handle' as const,
      message: 'Transition removed: clips do not have enough handle for any duration',
      affectedClipIds: ['a', 'b'],
    }
    const sent = mirrorDeleteSourceRanges({ breakages: [breakage] })
    const reported: unknown[] = []
    const stop = onDomainEvent('timeline.transitionBreakagesDetected', ({ breakages }) => {
      reported.push(breakages)
    })

    const result = await cutSourceRanges(['a'], { 'media-1': [{ start: 1.5, end: 1.9 }] }, 'REMOVE_SILENCE')
    stop()

    expect(result).toMatchObject({ cutClipCount: 1, refusals: [], error: null })
    expect(sent).toHaveLength(1)
    expect(reported).toEqual([[{ ...breakage, transition: expect.objectContaining(crossfade) }]])
  })

  it('refuses a reversed clip that plays a range instead of skipping it', async () => {
    seed([{ ...CLIP_A, isReversed: true }, CLIP_B])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(
      ['a', 'b'],
      { 'media-1': [{ start: 0.5, end: 1 }, { start: 4.5, end: 5 }] },
      'REMOVE_SILENCE',
    )

    expect(result.refusals).toEqual([{ kind: 'unmappedClips', names: ['clip.mp4'] }])
    expect(sent).toEqual([])
  })

  it('stops at an engine error and reports the clips it already cut', async () => {
    seed([CLIP_A, CLIP_B])
    mirrorDeleteSourceRanges({ failOn: 'b' })
    vi.spyOn(console, 'error').mockImplementation(() => {})

    const result = await cutSourceRanges(
      ['a', 'b'],
      { 'media-1': [{ start: 0.5, end: 1 }, { start: 4.5, end: 5 }] },
      'REMOVE_SILENCE',
    )

    expect(result).toMatchObject({ cutClipCount: 1, removedRangeCount: 1, error: 'no range falls inside the clip' })
    expect(timeline()[0]).toEqual({ from: 0, duration: 15, sourceStart: 0 })
  })

  it('dispatches nothing without the desktop engine', async () => {
    seed([CLIP_A])
    const dispatch = vi.fn()
    useSessionStore.setState({ dispatchCommand: dispatch })
    window.editorHost = {} as typeof window.editorHost

    const result = await cutSourceRanges(['a'], { 'media-1': [{ start: 0.5, end: 1 }] }, 'REMOVE_SILENCE')

    expect(result.cutClipCount).toBe(0)
    expect(result.error).toEqual(expect.any(String))
    expect(dispatch).not.toHaveBeenCalled()
  })

  it('names the composition being edited', async () => {
    seed([CLIP_A])
    useCompositionNavigationStore.setState({ activeCompositionId: 'comp-1' })
    const delta: SessionDelta = {
      revision: 2,
      command: 'deleteSourceRanges',
      compositionId: 'comp-1',
      changes: ['items'],
      affectedItemIds: ['a'],
      affectedFrameRanges: [],
    }
    const dispatch = vi.fn(async () => delta)
    useSessionStore.setState({ dispatchCommand: dispatch })

    await cutSourceRanges(['a'], { 'media-1': [{ start: 0.5, end: 1 }] }, 'REMOVE_SILENCE')

    expect(dispatch).toHaveBeenCalledWith(
      {
        op: 'deleteSourceRanges',
        composition_id: 'comp-1',
        item_id: 'a',
        ranges: [{ start: 0.5, end: 1 }],
        ripple_track_ids: SYNC_TRACKS,
      },
      { type: 'REMOVE_SILENCE', payload: { id: 'a' } },
    )
  })
})

describe('planSourceRangeCut', () => {
  beforeEach(() => {
    resetTimelineCompositionTestState()
    useEditorStore.setState({ linkedSelectionEnabled: true })
  })

  it('counts a range once and its seconds once when two clips play it', () => {
    // A plays source 0-3 s, C plays 2-5 s further along the timeline.
    seed([
      makeTimelineVideoItem({ id: 'a', durationInFrames: 90, sourceEnd: 90 }),
      makeTimelineVideoItem({ id: 'c', from: 120, durationInFrames: 90, sourceStart: 60, sourceEnd: 150 }),
    ])

    const plan = planSourceRangeCut(['a', 'c'], { 'media-1': [{ start: 1, end: 2.5 }, { start: 8, end: 9 }] })

    expect(plan.cuts.map((cut) => cut.itemId)).toEqual(['a', 'c'])
    expect(plan.rangeCount).toBe(1)
    expect(plan.seconds).toBeCloseTo(1.5)
    expect(plan.refusals).toEqual([])
  })
})
