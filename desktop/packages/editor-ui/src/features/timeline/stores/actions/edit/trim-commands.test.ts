import { describe, expect, it } from 'vitest'
import type { TextItem, TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
} from '../../../test-helpers'
import {
  buildRippleTrimCommand,
  buildRollTrimCommand,
  buildSlideTrimCommand,
  buildSlipTrimCommand,
  findSpeedCurveTrimBlocker,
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
      linked_item_ids: [],
      sync_locked_track_ids: ['a1', 'v2'],
    })
  })

  it('leaves a partner on a locked track out of the edit and out of the sync-locked tracks', () => {
    const ctx = context()
    const tracks = ctx.tracks.map((track) => (track.id === 'a1' ? { ...track, locked: true } : track))
    const built = buildRippleTrimCommand({ ...ctx, tracks }, 'c1', 'end', 10)

    expect(built?.command).toMatchObject({
      linked_item_ids: [],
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

    expect(built?.command).toMatchObject({ delta: -4, linked_edits: [] })
  })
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
})

describe('findSpeedCurveTrimBlocker', () => {
  const ramp = { keys: [{ frame: 0, speed: 1 }, { frame: 30, speed: 2 }] }

  /** The shared timeline with a speed curve on the items named. */
  function withRamps(ids: string[], overrides: Partial<TrimCommandContext> = {}) {
    const ctx = context(overrides)
    return {
      ...ctx,
      items: ctx.items.map((item) => (ids.includes(item.id) ? ({ ...item, speedCurve: ramp } as TimelineItem) : item)),
    }
  }

  const blockerId = (ctx: TrimCommandContext, gesture: Parameters<typeof findSpeedCurveTrimBlocker>[1]) =>
    findSpeedCurveTrimBlocker(ctx, gesture)?.id

  it('lets every gesture start when no item it re-times has a speed curve', () => {
    const ctx = withRamps(['logo'])
    expect(blockerId(ctx, { kind: 'ripple', itemId: 'c1', edge: 'end' })).toBeUndefined()
    expect(blockerId(ctx, { kind: 'roll', leftId: 'c1', rightId: 'c2' })).toBeUndefined()
    expect(blockerId(ctx, { kind: 'slip', itemId: 'c2' })).toBeUndefined()
    expect(blockerId(ctx, { kind: 'slide', itemId: 'c2' })).toBeUndefined()
  })

  it('blocks a ripple, roll or slip of the dragged clip when it has a speed curve', () => {
    const ctx = withRamps(['c1'])
    expect(blockerId(ctx, { kind: 'ripple', itemId: 'c1', edge: 'end' })).toBe('c1')
    expect(blockerId(ctx, { kind: 'slip', itemId: 'c1' })).toBe('c1')
    expect(blockerId(ctx, { kind: 'roll', leftId: 'c1', rightId: 'c2' })).toBe('c1')
    expect(blockerId(withRamps(['c2']), { kind: 'roll', leftId: 'c1', rightId: 'c2' })).toBe('c2')
  })

  it('blocks the gesture when a linked partner or roll counterpart it carries has a speed curve', () => {
    const ctx = withRamps(['c2a'])
    expect(blockerId(ctx, { kind: 'ripple', itemId: 'c2', edge: 'start' })).toBe('c2a')
    expect(blockerId(ctx, { kind: 'slip', itemId: 'c2' })).toBe('c2a')
    expect(blockerId(ctx, { kind: 'roll', leftId: 'c1', rightId: 'c2' })).toBe('c2a')

    const unlinked = withRamps(['c2a'], { linkedSelectionEnabled: false })
    expect(blockerId(unlinked, { kind: 'slip', itemId: 'c2' })).toBeUndefined()
    expect(blockerId(unlinked, { kind: 'roll', leftId: 'c1', rightId: 'c2' })).toBeUndefined()
  })

  it('blocks a ripple that cuts or trims a speed-ramped item at the edit point on a sync-locked track', () => {
    // t1 on sync-locked V2 straddles c1's end at 90; nothing on V2 touches c1's start at 0 but t1.
    const ctx = withRamps(['t1'])
    expect(blockerId(ctx, { kind: 'ripple', itemId: 'c1', edge: 'end' })).toBe('t1')
    expect(blockerId(ctx, { kind: 'ripple', itemId: 'c1', edge: 'start' })).toBe('t1')
    // A shrink of c2's start removes from 90 on; t2, which starts at 100, is out of reach at once.
    expect(blockerId(withRamps(['t2']), { kind: 'ripple', itemId: 'c2', edge: 'start' })).toBeUndefined()
    // Tracks without sync lock and locked tracks are not touched.
    expect(blockerId(withRamps(['bed', 'logo']), { kind: 'ripple', itemId: 'c1', edge: 'end' })).toBeUndefined()
  })

  it('blocks a slide by the neighbours it re-times, not by the slid clip that only moves', () => {
    expect(blockerId(withRamps(['c1']), { kind: 'slide', itemId: 'c2' })).toBe('c1')
    expect(blockerId(withRamps(['c1a']), { kind: 'slide', itemId: 'c2' })).toBe('c1a')
    expect(blockerId(withRamps(['c2']), { kind: 'slide', itemId: 'c2' })).toBeUndefined()
  })
})
