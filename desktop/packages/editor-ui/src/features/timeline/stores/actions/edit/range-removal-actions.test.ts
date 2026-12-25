import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, SessionDelta } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { Transition } from '@/types/transition'
import type { TimelineItem } from '@/types/timeline'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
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
import { getLinkedItemIds } from '../../../utils/linked-items'
import {
  cutSourceRanges,
  planSourceRangeCut,
  sourceRangeCutRefusalMessage,
} from './range-removal-actions'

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
  linkedGroupId?: string
}

function mergeSpans(spans: Array<[number, number]>): Array<[number, number]> {
  const sorted = [...spans].sort((a, b) => a[0] - b[0] || a[1] - b[1])
  const out: Array<[number, number]> = []
  for (const [a, b] of sorted) {
    const last = out.at(-1)
    if (last && a <= last[1]) last[1] = Math.max(last[1], b)
    else out.push([a, b])
  }
  return out
}

/**
 * Simulates the engine's `deleteSourceRanges` (`commands/transcript.rs`) for forward 1x clips whose media
 * runs at the timeline rate: single-clip or multi-clip `cuts`, respecting `locked_track_ids`, splitting
 * audio link groups per slice, and omitting UI display keys on newly split pieces.
 */
function engineDeleteSourceRanges(items: DocItem[], cmd: Extract<EditorCommand, { op: 'deleteSourceRanges' }>) {
  const targets = [
    ...(cmd.item_id && (cmd.ranges?.length || !cmd.cuts?.length)
      ? [{ item_id: cmd.item_id, ranges: cmd.ranges ?? [] }]
      : []),
    ...(cmd.cuts ?? []),
  ]
  const locked = new Set(cmd.locked_track_ids ?? [])
  const offset = (item: DocItem) => item.from - (item.sourceStart ?? 0)
  const spansByTrack = new Map<string, Array<[number, number]>>()

  for (const target of targets) {
    const anchor = items.find((item) => item.id === target.item_id)
    if (!anchor) throw new Error(`unknown item ${target.item_id}`)
    if (locked.has(anchor.trackId)) throw new Error(`item ${anchor.id} sits on locked track ${anchor.trackId}`)
    const spans = target.ranges
      .map((range) => {
        const local = (seconds: number) => seconds * FPS - (anchor.sourceStart ?? 0)
        const k0 = Math.max(0, Math.floor(local(range.start) + 1e-6))
        const k1 = Math.min(anchor.durationInFrames, Math.ceil(local(range.end) - 1e-6))
        return [anchor.from + k0, anchor.from + k1] as [number, number]
      })
      .filter(([r0, r1]) => r1 > r0)
    if (spans.length === 0) continue

    const group = items.filter(
      (item) =>
        item.id === anchor.id ||
        (item.mediaId === anchor.mediaId &&
          offset(item) === offset(anchor) &&
          item.from < anchor.from + anchor.durationInFrames &&
          item.from + item.durationInFrames > anchor.from),
    )
    const tracks = new Set([
      ...group.map((item) => item.trackId),
      ...(cmd.ripple_track_ids ?? []),
    ])
    for (const trackId of tracks) {
      if (locked.has(trackId)) continue
      const list = spansByTrack.get(trackId) ?? []
      list.push(...spans)
      spansByTrack.set(trackId, list)
    }
  }

  const affected: string[] = []
  const splitOrigins = new Set<string>()
  const freshId = (base: string) => {
    let n = 1
    while (items.some((item) => item.id === `${base}~cut${n}`)) n += 1
    return `${base}~cut${n}`
  }

  for (const [trackId, rawSpans] of spansByTrack) {
    const spans = mergeSpans(rawSpans).reverse()
    for (const [r0, r1] of spans) {
      const touching = items.filter(
        (item) => item.trackId === trackId && item.from < r1 && item.from + item.durationInFrames > r0,
      )
      for (const item of touching) {
        const end = item.from + item.durationInFrames
        const sourceStart = item.sourceStart ?? 0
        if (end > r1) {
          const { label: _l, src: _s, originId: _o, thumbnailUrl: _t, linkedGroupId, ...engineKeys } = item
          const rightId = freshId(item.id)
          const right: DocItem = {
            ...engineKeys,
            ...(item.type === 'audio' && linkedGroupId ? { linkedGroupId } : {}),
            id: rightId,
            from: r1,
            durationInFrames: end - r1,
            ...(item.sourceStart !== undefined
              ? {
                  sourceStart: sourceStart + (r1 - item.from),
                  sourceEnd: sourceStart + (end - item.from),
                }
              : {}),
          }
          items.push(right)
          affected.push(rightId)
          splitOrigins.add(rightId)
        }
        if (item.from < r0) {
          item.durationInFrames = r0 - item.from
          if (item.sourceStart !== undefined) item.sourceEnd = sourceStart + item.durationInFrames
        } else {
          items.splice(items.indexOf(item), 1)
        }
        affected.push(item.id)
      }
      for (const other of items) {
        if (other.trackId === trackId && other.from >= r1) {
          other.from -= r1 - r0
          affected.push(other.id)
        }
      }
    }
  }

  // Split audio link groups per slice, matching `split_audio_link_groups` in `commands/transcript.rs`.
  const audioByGroup = new Map<string, DocItem[]>()
  for (const item of items) {
    if (item.type === 'audio' && item.linkedGroupId) {
      const list = audioByGroup.get(item.linkedGroupId) ?? []
      list.push(item)
      audioByGroup.set(item.linkedGroupId, list)
    }
  }
  for (const [groupId, members] of audioByGroup) {
    if (!members.some((item) => splitOrigins.has(item.id))) continue
    const starts = Array.from(new Set(members.map((item) => item.from))).sort((a, b) => a - b)
    if (starts.length <= 1) continue
    starts.forEach((start, index) => {
      const nextGroup = index === 0 ? groupId : `${groupId}~cut${index}`
      for (const member of members) {
        if (member.from === start) member.linkedGroupId = nextGroup
      }
    })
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
    const targetIds = [
      ...(cmd.item_id ? [cmd.item_id] : []),
      ...(cmd.cuts?.map((c) => c.item_id) ?? []),
    ]
    if (options.failOn && targetIds.includes(options.failOn)) {
      throw new Error('no range falls inside the clip')
    }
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

  it('cuts multiple clips in a single atomic engine command (one undo step) and carries display keys', async () => {
    seed([CLIP_A, CLIP_B])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(
      ['a', 'b'],
      { 'media-1': [{ start: 0.5, end: 1 }, { start: 4.5, end: 5 }, { start: 10, end: 11 }] },
      'REMOVE_SILENCE',
    )

    expect(sent).toEqual([
      {
        op: 'deleteSourceRanges',
        cuts: [
          { item_id: 'a', ranges: [{ start: 0.5, end: 1 }] },
          { item_id: 'b', ranges: [{ start: 4.5, end: 5 }] },
        ],
        ripple_track_ids: SYNC_TRACKS,
      },
    ])
    expect(result).toMatchObject({ cutClipCount: 2, removedRangeCount: 2, refusals: [], error: null })
    expect(result.newItemIds.toSorted()).toEqual(['a~cut1', 'b~cut1'])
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

  it('gives each split slice of a linked video+audio pair its own distinct link group (#41)', async () => {
    seed([
      makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'au', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
    ])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(['v', 'au'], { 'media-1': [{ start: 1, end: 2 }] }, 'REMOVE_TRANSCRIPT_SELECTION')

    expect(sent).toHaveLength(1)
    expect(result).toMatchObject({ cutClipCount: 2, removedRangeCount: 1, error: null })
    const expected = [
      { from: 0, duration: 30, sourceStart: 0 },
      { from: 30, duration: 30, sourceStart: 60 },
    ]
    expect(timeline('track-v1')).toEqual(expected)
    expect(timeline('track-a1')).toEqual(expected)
    const { items, itemById } = useItemsStore.getState()
    expect(itemById['v']?.linkedGroupId).toBe('g')
    expect(itemById['au']?.linkedGroupId).toBe('g')
    expect(itemById['v~cut1']).toMatchObject({ label: 'clip.mp4', src: 'blob:video', linkedGroupId: 'g~cut1' })
    expect(itemById['au~cut1']).toMatchObject({ label: 'clip.wav', src: 'blob:audio', linkedGroupId: 'g~cut1' })
    // Deleting one piece only links its own slice, never the other slice of the original clip.
    expect(getLinkedItemIds(items, 'v').toSorted()).toEqual(['au', 'v'])
    expect(getLinkedItemIds(items, 'v~cut1').toSorted()).toEqual(['au~cut1', 'v~cut1'])
  })

  it('assigns distinct link groups to split video-only pieces with no audio sibling (#41)', async () => {
    seed([makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'vg' })])
    mirrorDeleteSourceRanges()

    await cutSourceRanges(['v'], { 'media-1': [{ start: 0.5, end: 1 }, { start: 1.5, end: 2 }] }, 'REMOVE_SILENCE')

    const { itemById } = useItemsStore.getState()
    const groups = [itemById['v']?.linkedGroupId, itemById['v~cut1']?.linkedGroupId, itemById['v~cut2']?.linkedGroupId]
    expect(groups.every(Boolean)).toBe(true)
    expect(new Set(groups).size).toBe(3)
  })

  it('passes locked_track_ids and never cuts or ripples locked tracks (#42)', async () => {
    seed([
      makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90 }),
      makeTimelineAudioItem({ id: 'au', durationInFrames: 90, sourceEnd: 90 }),
    ])
    useItemsStore.getState().setTracks(
      useItemsStore.getState().tracks.map((track) => (track.id === 'track-a1' ? { ...track, locked: true } : track)),
    )
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(['v', 'au'], { 'media-1': [{ start: 1, end: 2 }] }, 'REMOVE_SILENCE')

    expect(result).toMatchObject({ cutClipCount: 1, removedRangeCount: 1, error: null })
    expect(sent).toEqual([
      {
        op: 'deleteSourceRanges',
        item_id: 'v',
        ranges: [{ start: 1, end: 2 }],
        ripple_track_ids: ['track-v1'],
        locked_track_ids: ['track-a1'],
      },
    ])
    expect(timeline('track-v1')).toEqual([
      { from: 0, duration: 30, sourceStart: 0 },
      { from: 30, duration: 30, sourceStart: 60 },
    ])
    expect(timeline('track-a1')).toEqual([{ from: 0, duration: 90, sourceStart: 0 }])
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

  it('allows cutting keyframed clips because the engine remaps keyframes across pieces (#43)', async () => {
    seed([CLIP_A, CLIP_B])
    useKeyframesStore.getState().setKeyframes([
      { itemId: 'a', properties: [{ property: 'opacity', keyframes: [{ id: 'k', frame: 0, value: 1 }] }] } as unknown as ItemKeyframes,
    ])
    const sent = mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(['a', 'b'], { 'media-1': [{ start: 0.5, end: 1 }] }, 'REMOVE_SILENCE')

    expect(result).toMatchObject({ cutClipCount: 1, removedRangeCount: 1, refusals: [], error: null })
    expect(sent).toHaveLength(1)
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

  it('leaves the timeline untouched when the atomic engine command fails (#40)', async () => {
    seed([CLIP_A, CLIP_B])
    mirrorDeleteSourceRanges({ failOn: 'b' })
    vi.spyOn(console, 'error').mockImplementation(() => {})

    const result = await cutSourceRanges(
      ['a', 'b'],
      { 'media-1': [{ start: 0.5, end: 1 }, { start: 4.5, end: 5 }] },
      'REMOVE_SILENCE',
    )

    expect(result).toMatchObject({ cutClipCount: 0, removedRangeCount: 0, error: 'no range falls inside the clip' })
    expect(timeline()).toEqual([
      { from: 0, duration: 60, sourceStart: 0 },
      { from: 60, duration: 60, sourceStart: 120 },
    ])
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
      undefined,
      1,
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

  it('refuses cuts when a linked partner sits on a locked track (DATA-47)', () => {
    seed([
      makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'au', durationInFrames: 90, sourceEnd: 90, linkedGroupId: 'g' }),
    ])
    useItemsStore.getState().setTracks(
      useItemsStore.getState().tracks.map((track) => (track.id === 'track-a1' ? { ...track, locked: true } : track)),
    )

    const plan = planSourceRangeCut(['v'], { 'media-1': [{ start: 1, end: 2 }] })
    expect(plan.refusals).toEqual([{ kind: 'linkedClips', names: ['clip.wav'] }])
  })

  it('preserves transcriptCaptions, remaps currentFrame, re-links J/L-cut slices by lineage, and omits originId from displayMeta (DATA-09, DATA-43, DATA-47)', async () => {
    const captions = {
      type: 'transcript' as const,
      mediaId: 'media-1',
      enabled: true,
      updatedAt: 10,
      cues: [{ id: 'c1', startSeconds: 0, endSeconds: 3, text: 'Hello' }],
    }
    seed([
      makeTimelineVideoItem({
        id: 'v',
        from: 0,
        durationInFrames: 90,
        sourceStart: 0,
        sourceEnd: 90,
        linkedGroupId: 'g',
        transcriptCaptions: captions,
      }),
      // J-cut audio starting 15 frames later with matching source offset (offset = from - sourceStart = 0).
      makeTimelineAudioItem({
        id: 'au',
        from: 15,
        durationInFrames: 75,
        sourceStart: 15,
        sourceEnd: 90,
        linkedGroupId: 'g',
      }),
    ])
    usePlaybackStore.getState().setCurrentFrame(75)
    mirrorDeleteSourceRanges()

    const result = await cutSourceRanges(
      ['v', 'au'],
      { 'media-1': [{ start: 1, end: 2 }] },
      'REMOVE_TRANSCRIPT_SELECTION',
    )

    expect(result).toMatchObject({ cutClipCount: 2, removedRangeCount: 1, error: null })
    // Frame 75 was after removed span [30, 60] (30 frames) -> remapped to 45.
    expect(usePlaybackStore.getState().currentFrame).toBe(45)
    const { itemById } = useItemsStore.getState()
    // Virtual transcript captions survived on split right half.
    expect(itemById['v~cut1']?.transcriptCaptions).toEqual(captions)
    // J-cut pieces pair by lineage index even though v.from=0 != au.from=15.
    expect(itemById['v']?.linkedGroupId).toBe(itemById['au']?.linkedGroupId)
    expect(itemById['v~cut1']?.linkedGroupId).toBe(itemById['au~cut1']?.linkedGroupId)
    expect(itemById['v']?.linkedGroupId).not.toBe(itemById['v~cut1']?.linkedGroupId)
    // displayMeta must NOT store Rust-owned originId or linkedGroupId.
    const meta = useSessionStore.getState().displayMeta?.itemsById ?? {}
    expect(meta['v~cut1']).not.toHaveProperty('originId')
    expect(meta['v~cut1']).not.toHaveProperty('linkedGroupId')
    expect(meta['v~cut1']?.transcriptCaptions).toEqual(captions)
  })

  it('maps Rust non-constant-speed refusal errors into localized unmappedClips refusals', async () => {
    seed([makeTimelineVideoItem({ id: 'a', label: 'Clip A', from: 0, durationInFrames: 60, sourceStart: 0, sourceEnd: 60 })])
    const bridge = window.editorHost!.session!
    vi.spyOn(bridge, 'applyCommand').mockRejectedValue(
      new Error(
        'invalid command: item `a` is not a video or audio clip playing its media forward at a constant speed',
      ),
    )

    const result = await cutSourceRanges(
      ['a'],
      { 'media-1': [{ start: 0.5, end: 1.0 }] },
      'REMOVE_TRANSCRIPT_SELECTION',
    )

    expect(result.cutClipCount).toBe(0)
    expect(result.error).toBeNull()
    expect(result.refusals).toEqual([{ kind: 'unmappedClips', names: ['Clip A'] }])
    expect(sourceRangeCutRefusalMessage(result.refusals)).toContain('Clip A')
  })
})
