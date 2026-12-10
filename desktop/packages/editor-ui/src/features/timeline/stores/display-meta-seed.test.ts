import { describe, expect, it } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import { seedSplitRightHalves } from './display-meta-seed'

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

describe('seedSplitRightHalves', () => {
  it('carries the display fields the session drops to each right half', () => {
    const seed = seedSplitRightHalves([video, title], { c1: 'c1-r', t1: 't1-r' }, () => 'unused')
    expect(seed['c1-r']).toEqual({
      label: 'Clip one',
      src: 'blob:clip-one',
      thumbnailUrl: 'blob:thumb',
      originId: 'o1',
      sourceDuration: 300,
    })
    expect(seed['t1-r']).toEqual({ label: 'Title' })
  })

  it('links the right halves of one cut linked pair to each other under a new group', () => {
    let next = 0
    const seed = seedSplitRightHalves([video, audio], { c1: 'c1-r', c1a: 'c1a-r' }, () => `group-${++next}`)
    expect(seed['c1-r']?.linkedGroupId).toBe('group-1')
    expect(seed['c1a-r']?.linkedGroupId).toBe('group-1')
  })

  it('leaves a lone right half of a linked group unlinked', () => {
    const seed = seedSplitRightHalves([video, audio], { c1: 'c1-r' }, () => 'never')
    expect(seed['c1-r']?.linkedGroupId).toBeUndefined()
  })

  it('ignores split ids of items it does not know', () => {
    expect(seedSplitRightHalves([video], { gone: 'gone-r' })).toEqual({})
  })
})
