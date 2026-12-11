import { describe, expect, it } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import { seedSplitRightHalves, splitLinkGroupIds } from './display-meta-seed'

const video = {
  id: 'c1',
  type: 'video',
  trackId: 'v1',
  from: 0,
  durationInFrames: 90,
  label: 'Clip one',
  mediaId: 'm1',
  src: 'blob:clip-one',
  thumbnailUrl: 'blob:thumb',
  originId: 'o1',
  linkedGroupId: 'g1',
  sourceDuration: 300,
} as TimelineItem
const audio = {
  id: 'c1a',
  type: 'audio',
  trackId: 'a1',
  from: 0,
  durationInFrames: 90,
  label: 'Clip one',
  mediaId: 'm1',
  src: 'blob:clip-one',
  originId: 'o1',
  linkedGroupId: 'g1',
  sourceDuration: 300,
} as TimelineItem
const title = { id: 't1', type: 'text', trackId: 'v2', from: 0, durationInFrames: 120, label: 'Title', text: 'hi' } as TimelineItem

describe('splitLinkGroupIds', () => {
  it('gives a linked group with two or more cut items one new group', () => {
    let next = 0
    expect(splitLinkGroupIds([video, audio], { c1: 'c1-r', c1a: 'c1a-r' }, () => `group-${++next}`)).toEqual({
      g1: 'group-1',
    })
  })

  it('names no group for a lone cut item, an unlinked item or an unknown id', () => {
    const never = () => {
      throw new Error('no group expected')
    }
    expect(splitLinkGroupIds([video, audio, title], { c1: 'c1-r', t1: 't1-r', gone: 'gone-r' }, never)).toEqual({})
  })
})

describe('seedSplitRightHalves', () => {
  it('carries pure UI display fields the session drops to each right half without duplicating originId', () => {
    const seed = seedSplitRightHalves([video, title], { c1: 'c1-r', t1: 't1-r' }, {})
    expect(seed['c1-r']).toEqual({
      label: 'Clip one',
      src: 'blob:clip-one',
      thumbnailUrl: 'blob:thumb',
      sourceDuration: 300,
    })
    expect(seed['c1-r']).not.toHaveProperty('originId')
    expect(seed['t1-r']).toEqual({ label: 'Title' })
  })

  it('links right halves to the new group the command names for their group', () => {
    const seed = seedSplitRightHalves([video, audio], { c1: 'c1-r', c1a: 'c1a-r' }, { g1: 'group-1' })
    expect(seed['c1-r']?.linkedGroupId).toBe('group-1')
    expect(seed['c1a-r']?.linkedGroupId).toBe('group-1')
  })

  it('leaves a right half unlinked when the command names no group for its group', () => {
    const seed = seedSplitRightHalves([video, audio], { c1: 'c1-r' }, {})
    expect(seed['c1-r']?.linkedGroupId).toBeUndefined()
  })

  it('ignores split ids of items it does not know', () => {
    expect(seedSplitRightHalves([video], { gone: 'gone-r' }, {})).toEqual({})
  })
})
