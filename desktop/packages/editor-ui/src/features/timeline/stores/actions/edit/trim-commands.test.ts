import { describe, expect, it } from 'vitest'
import type { TextItem, TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
} from '../../../test-helpers'
import {
  buildEdgeTrimCommand,
  buildRippleTrimCommand,
  buildRollTrimCommand,
  buildSlideTrimCommand,
  buildSlipTrimCommand,
  type TrimCommandContext,
} from './trim-commands'

function title(id: string, trackId: string, from: number, durationInFrames: number): TextItem {
  return { id, type: 'text', trackId, from, durationInFrames, label: `Title ${id}`, text: id } as TextItem
}

/**
 * V1/A1 hold two linked clips that meet at frame 90. V2 is sync-locked with titles that meet at
 * frame 100; A2 has sync lock off; V3 is locked.
 */
function timeline(): { items: TimelineItem[]; tracks: TimelineTrack[] } {
  return {
    tracks: [
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
      makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: 2 }),
      makeTimelineTrack({ id: 'a2', name: 'A2', kind: 'audio', order: 3, syncLock: false }),
      makeTimelineTrack({ id: 'v3', name: 'V3', kind: 'video', order: 4, locked: true }),
    ],
    items: [
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      makeTimelineVideoItem({ id: 'c2', trackId: 'v1', from: 90, durationInFrames: 60, mediaId: 'm2', sourceStart: 100, sourceEnd: 160, sourceDuration: undefined, linkedGroupId: 'g2' }),
      makeTimelineAudioItem({ id: 'c2a', trackId: 'a1', from: 90, durationInFrames: 60, mediaId: 'm2', sourceStart: 100, sourceEnd: 160, sourceDuration: undefined, linkedGroupId: 'g2' }),
      title('t1', 'v2', 0, 100),
      title('t2', 'v2', 100, 100),
      makeTimelineAudioItem({ id: 'bed', trackId: 'a2', durationInFrames: 200, mediaId: 'm3', sourceEnd: 200, sourceDuration: 900 }),
      makeTimelineVideoItem({ id: 'logo', trackId: 'v3', durationInFrames: 200, mediaId: 'm4', sourceEnd: 200 }),
    ],
  }
}

function context(overrides: Partial<TrimCommandContext> = {}): TrimCommandContext {
  let next = 0
  return {
    ...timeline(),
    linkedSelectionEnabled: true,
    mediaFrames: (item) => (item.mediaId === 'm2' ? 240 : undefined),
    compositionId: undefined,
    newId: () => `new-${++next}`,
    ...overrides,
  }
}

describe('buildRippleTrimCommand', () => {
  it('carries the linked partner and splits sync-locked items straddling the end edit point', () => {
    const built = buildRippleTrimCommand(context(), 'c1', 'end', -30)

    expect(built?.command).toEqual({
      op: 'rippleTrim',
      item_id: 'c1',
      edge: 'end',
      delta: -30,
      linked_item_ids: ['c1a'],
      sync_locked_track_ids: ['v2'],
      locked_track_ids: ['v3'],
      split_ids: { t1: 'new-1' },
      split_group_ids: {},
      media_durations: { m1: 300 },
    })
    expect(built?.seed).toEqual({ itemsById: { 'new-1': { label: 'Title t1' } } })
  })

  it('names one new link group for the right halves of a linked pair it cuts on sync-locked tracks', () => {
    const built = buildRippleTrimCommand(context({ linkedSelectionEnabled: false }), 't1', 'end', 10)
    const command = built?.command as { split_ids: Record<string, string>; split_group_ids: Record<string, string> }

    const videoHalf = command.split_ids.c2!
    const audioHalf = command.split_ids.c2a!
    const group = command.split_group_ids.g2!
    expect(command.split_group_ids).toEqual({ g2: group })
    expect([videoHalf, audioHalf]).not.toContain(group)
    expect(built?.seed?.itemsById?.[videoHalf]?.linkedGroupId).toBe(group)
    expect(built?.seed?.itemsById?.[audioHalf]?.linkedGroupId).toBe(group)
  })

  // The session splits only the items its clamped range needs and ignores the other ids.
  it('names a split id for every sync-locked item straddling the clip start on a start edge', () => {
    const built = buildRippleTrimCommand(context(), 'c2', 'start', 15)

    expect(built?.command).toMatchObject({
      item_id: 'c2',
      edge: 'start',
      delta: 15,
      linked_item_ids: ['c2a'],
      split_ids: { t1: 'new-1' },
      media_durations: { m2: 240 },
    })
  })

  it('trims only the anchor with linked selection off, so its partner track is sync-locked', () => {
    const built = buildRippleTrimCommand(context({ linkedSelectionEnabled: false }), 'c1', 'end', 10)

    expect(built?.command).toMatchObject({
      linked_selection: false,
      sync_locked_track_ids: ['a1', 'v2'],
    })
  })

  it('leaves a partner on a locked track out of the edit and out of the sync-locked tracks', () => {
    const ctx = context()
    const tracks = ctx.tracks.map((track) => (track.id === 'a1' ? { ...track, locked: true } : track))
    const built = buildRippleTrimCommand({ ...ctx, tracks }, 'c1', 'end', 10)

    expect(built?.command).toMatchObject({
      linked_selection: false,
      sync_locked_track_ids: ['v2'],
      locked_track_ids: ['a1', 'v3'],
    })
  })

  it('builds nothing for a zero delta or an unknown item', () => {
    expect(buildRippleTrimCommand(context(), 'c1', 'end', 0)).toBeNull()
    expect(buildRippleTrimCommand(context(), 'c1', 'end', 0.4)).toBeNull()
    expect(buildRippleTrimCommand(context(), 'missing', 'end', 5)).toBeNull()
  })
})

describe('buildRollTrimCommand', () => {
  it('rolls the linked counterpart pair and sends every known media length', () => {
    const built = buildRollTrimCommand(context(), 'c1', 'c2', 12)

    expect(built?.command).toEqual({
      op: 'rollTrim',
      left_item_id: 'c1',
      right_item_id: 'c2',
      delta: 12,
      linked_edits: [{ leftItemId: 'c1a', rightItemId: 'c2a' }],
      locked_track_ids: ['v3'],
      media_durations: { m1: 300, m2: 240 },
    })
    expect(built?.seed).toBeUndefined()
  })

  it('rolls one edit point with linked selection off', () => {
    const built = buildRollTrimCommand(context({ linkedSelectionEnabled: false }), 'c1', 'c2', -4)

    expect(built?.command).toMatchObject({ delta: -4, linked_selection: false })
  })
})

describe('solo trim selection', () => {
  it('excludes inherited locks from both linked partners and sync-locked ripple tracks', () => {
    const ctx = context()
    ctx.tracks = [
      makeTimelineTrack({ id: 'group', name: 'Group', order: 5, isGroup: true, locked: true }),
      ...ctx.tracks.map((track) => track.id === 'a1' ? { ...track, parentTrackId: 'group' } : track),
    ]
    expect(buildEdgeTrimCommand(ctx, 'c1', 'end', -10)?.command).toMatchObject({
      linked_item_ids: [], locked_track_ids: ['a1', 'v3'],
    })
    const ripple = buildRippleTrimCommand(ctx, 'c1', 'end', 10)
    expect(ripple?.command).toMatchObject({ sync_locked_track_ids: ['v2'] })
    for (const edit of [ripple, buildRollTrimCommand(ctx, 'c1', 'c2', 10), buildSlipTrimCommand(ctx, 'c1', 10), buildSlideTrimCommand(ctx, 'c1', 10)]) {
      expect(edit?.command).toMatchObject({ linked_selection: false, locked_track_ids: ['a1', 'v3'] })
    }
  })

  it.each(['disabled', 'locked', 'out of sync', 'unlinked'])(
    'does not let the session rediscover an excluded partner (%s)',
    (reason) => {
      const ctx = context({ linkedSelectionEnabled: reason !== 'disabled' })
      if (reason === 'locked') {
        ctx.tracks = ctx.tracks.map((track) => track.id === 'a1' ? { ...track, locked: true } : track)
      } else if (reason === 'out of sync') {
        ctx.items = ctx.items.map((item) => item.id === 'c1a' ? { ...item, from: 1 } : item)
      } else if (reason === 'unlinked') {
        ctx.items = ctx.items.filter((item) => item.id !== 'c1a')
      }
      for (const edit of [
        buildRippleTrimCommand(ctx, 'c1', 'end', 10),
        buildRollTrimCommand(ctx, 'c1', 'c2', 10),
        buildSlipTrimCommand(ctx, 'c1', 10),
        buildSlideTrimCommand(ctx, 'c1', 10),
      ]) {
        expect(edit?.command).toMatchObject({ linked_selection: false })
        expect(edit?.command).not.toHaveProperty('linked_item_ids')
        expect(edit?.command).not.toHaveProperty('linked_edits')
      }
    },
  )
})

describe('buildSlipTrimCommand', () => {
  it('sends the gesture delta as source frames of the anchor with its partner', () => {
    const built = buildSlipTrimCommand(context(), 'c2', -18)

    expect(built?.command).toEqual({
      op: 'slipTrim',
      item_id: 'c2',
      delta: -18,
      linked_item_ids: ['c2a'],
      locked_track_ids: ['v3'],
      media_durations: { m2: 240 },
    })
  })
})

describe('buildSlideTrimCommand', () => {
  it('sends the media lengths of the neighbours the slid clips abut', () => {
    const built = buildSlideTrimCommand(context({ compositionId: 'comp-1' }), 'c2', -10)

    expect(built?.command).toEqual({
      op: 'slideTrim',
      composition_id: 'comp-1',
      item_id: 'c2',
      delta: -10,
      linked_item_ids: ['c2a'],
      locked_track_ids: ['v3'],
      media_durations: { m1: 300, m2: 240 },
    })
  })

  it('omits origin_ids because Rust Session owns item originId continuity', () => {
    const ctx = context()
    ctx.items = ctx.items.map((item) =>
      item.id === 'c1' || item.id === 'c2' || item.id === 'c2a' ? { ...item, originId: `o-${item.id}` } : item,
    )

    const built = buildSlideTrimCommand(ctx, 'c2', 5)
    expect(built?.command).not.toHaveProperty('origin_ids')
  })
})
