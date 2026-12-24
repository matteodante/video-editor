import { describe, expect, it } from 'vitest'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  filterTransformParentCandidates,
  getClipParentCandidates,
  getSharedTransformParentId,
} from './transform-parent-candidates'

const clip = (id: string, overrides: Partial<TimelineItem> = {}): TimelineItem =>
  ({
    id,
    type: 'shape',
    trackId: 'v1',
    from: 0,
    durationInFrames: 30,
    label: id,
    ...overrides,
  }) as TimelineItem

const following = (id: string, parentItemId: string) =>
  clip(id, { transformParent: { parentItemId } as TimelineItem['transformParent'] })

const tracks = [
  { id: 'v1', name: 'V1', order: 1 },
  { id: 'v2', name: 'V2', order: 0 },
] as TimelineTrack[]

function possibleParents(items: TimelineItem[], childItemIds: string[]): string[] {
  const itemById = Object.fromEntries(items.map((item) => [item.id, item]))
  return filterTransformParentCandidates(
    getClipParentCandidates(items, tracks),
    childItemIds,
    itemById,
    {},
  ).map(({ item }) => item.id)
}

describe('clips that a clip can follow', () => {
  it('lists the top track first, then in time, with the track name', () => {
    const items = [clip('late', { from: 40 }), clip('early'), clip('top', { trackId: 'v2' })]
    expect(getClipParentCandidates(items, tracks).map(({ item, mark }) => [item.id, mark])).toEqual([
      ['top', 'V2'],
      ['early', 'V1'],
      ['late', 'V1'],
    ])
  })

  it('does not repeat a track that has the name of its clip', () => {
    expect(getClipParentCandidates([clip('one', { label: 'V1' })], tracks)[0]?.mark).toBe('')
  })

  it('leaves out the clip itself, sound, adjustment layers and everything that follows it', () => {
    const items = [
      clip('hand'),
      following('finger', 'hand'),
      following('ring', 'finger'),
      clip('arm'),
      clip('voice', { type: 'audio' } as Partial<TimelineItem>),
      clip('grade', { type: 'adjustment' } as Partial<TimelineItem>),
    ]
    expect(possibleParents(items, ['hand'])).toEqual(['arm'])
  })

  it('keeps the parent a clip already has', () => {
    expect(possibleParents([clip('hand'), following('finger', 'hand')], ['finger'])).toEqual(['hand'])
  })

  it('offers several clips only what all of them can follow', () => {
    const items = [clip('hand'), following('finger', 'hand'), clip('arm'), clip('body')]
    expect(possibleParents(items, ['hand', 'arm'])).toEqual(['body'])
  })
})

describe('the parent of several clips', () => {
  it('is the shared one, none, or mixed', () => {
    expect(getSharedTransformParentId([following('a', 'p'), following('b', 'p')])).toBe('p')
    expect(getSharedTransformParentId([clip('a'), clip('b')])).toBeUndefined()
    expect(getSharedTransformParentId([following('a', 'p'), clip('b')])).toBe('mixed')
  })
})
