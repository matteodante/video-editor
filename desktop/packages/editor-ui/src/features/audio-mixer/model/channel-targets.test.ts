import { describe, expect, it } from 'vitest'
import {
  buildChannelMapPlan,
  eachChannelMono,
  stereoPairs,
  validateTargets,
  type ChannelTargetDraft,
} from './channel-targets'

function counter(prefix: string) {
  let n = 0
  return () => `${prefix}${++n}`
}

const options = (firstTrackId?: string) => ({
  firstTrackId,
  newTrackName: (n: number) => `A${n + 2}`,
  createKey: counter('k'),
})

describe('channel presets', () => {
  it('maps every channel to its own mono track, the first staying on the clip track', () => {
    const drafts = eachChannelMono(4, options('a1'))
    expect(drafts.map((d) => d.channels)).toEqual([[0], [1], [2], [3]])
    expect(drafts[0]?.track).toEqual({ kind: 'existing', trackId: 'a1' })
    expect(drafts.slice(1).map((d) => d.track)).toEqual([
      { kind: 'new', name: 'A2' },
      { kind: 'new', name: 'A3' },
      { kind: 'new', name: 'A4' },
    ])
  })

  it('pairs channels into stereo tracks with an odd last channel mono', () => {
    expect(stereoPairs(5, options()).map((d) => d.channels)).toEqual([[0, 1], [2, 3], [4]])
    expect(stereoPairs(8, options()).every((d) => d.track.kind === 'new')).toBe(true)
  })
})

describe('target validation', () => {
  const draft = (channels: number[], track: ChannelTargetDraft['track']): ChannelTargetDraft => ({
    key: channels.join('-') || 'none',
    channels,
    track,
  })

  it('accepts mono and stereo targets inside the source', () => {
    const drafts = [draft([0, 1], { kind: 'existing', trackId: 'a1' }), draft([3], { kind: 'new', name: 'Boom' })]
    expect(validateTargets(drafts, 4, new Set(['a1']))).toEqual([])
  })

  it('refuses what the engine would refuse', () => {
    expect(validateTargets([], 4, new Set())).toEqual([{ kind: 'noTargets' }])
    const issues = validateTargets(
      [
        draft([0, 1, 2], { kind: 'new', name: 'Wide' }),
        draft([4], { kind: 'new', name: '  ' }),
        draft([0], { kind: 'existing', trackId: 'gone' }),
      ],
      4,
      new Set(['a1']),
    )
    expect(issues).toEqual([
      { kind: 'channelCount', key: '0-1-2' },
      { kind: 'channelRange', key: '4', channel: 4 },
      { kind: 'emptyName', key: '4' },
      { kind: 'unknownTrack', key: '0' },
    ])
  })

  it('keeps every target on its own free track', () => {
    const issues = validateTargets(
      [
        draft([0], { kind: 'existing', trackId: 'a1' }),
        draft([1], { kind: 'existing', trackId: 'a1' }),
        draft([2], { kind: 'existing', trackId: 'a2' }),
      ],
      4,
      new Set(['a1', 'a2']),
      new Set(['a2']),
    )
    expect(issues).toEqual([
      { kind: 'sharedTrack', key: '1' },
      { kind: 'busyTrack', key: '2' },
    ])
  })
})

describe('channel map command', () => {
  const drafts: ChannelTargetDraft[] = [
    { key: 'k1', channels: [0, 1], track: { kind: 'existing', trackId: 'a1' } },
    { key: 'k2', channels: [2], track: { kind: 'new', name: ' Boom ' } },
  ]

  it('keeps an audio clip on the first target and sends 0-based channels', () => {
    const plan = buildChannelMapPlan({
      itemId: 'clip',
      itemType: 'audio',
      compositionId: null,
      drafts,
      createTrackId: counter('track-'),
      createItemId: counter('item-'),
    })
    expect(plan.command).toEqual({
      op: 'mapClipChannels',
      composition_id: null,
      item_id: 'clip',
      targets: [
        { channels: [0, 1], trackId: 'a1' },
        { channels: [2], trackId: 'track-1', newItemId: 'item-1' },
      ],
    })
    expect(plan.newTracks).toEqual([{ id: 'track-1', name: 'Boom' }])
    expect(plan.newItemIds).toEqual(['item-1'])
  })

  it('gives every target of a video clip a new audio clip', () => {
    const plan = buildChannelMapPlan({
      itemId: 'video',
      itemType: 'video',
      compositionId: 'comp',
      drafts,
      createTrackId: counter('track-'),
      createItemId: counter('item-'),
    })
    expect(plan.command.targets.map((t) => t.newItemId)).toEqual(['item-1', 'item-2'])
    expect(plan.command.composition_id).toBe('comp')
  })
})
