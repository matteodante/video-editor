import { describe, expect, it } from 'vitest'
import type { AnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { getTextLaneBaseValue } from './text-lane-properties'

const item = {
  type: 'text',
  textAnimators: [
    { id: 'a', properties: { position: [12, -40], blur: 3 }, selectors: [{ id: 's', start: 25 }] },
    { id: 'b', properties: { scale: [80, 60], opacity: 0 }, selectors: [] },
  ],
} as unknown as TimelineItem
const base = (property: string) => getTextLaneBaseValue(item, property as AnimatableProperty)

describe('getTextLaneBaseValue', () => {
  it('reads each half of a stored pair', () => {
    expect(['X', 'Y'].map((axis) => base(`textAnimator:a:position${axis}`))).toEqual([12, -40])
    expect(['X', 'Y'].map((axis) => base(`textAnimator:b:scale${axis}`))).toEqual([80, 60])
  })

  it('reads single values and selectors', () => {
    expect(base('textAnimator:a:blur')).toBe(3)
    expect(base('textAnimator:b:opacity')).toBe(0)
    expect(base('textSelector:a:s:start')).toBe(25)
  })

  it('starts from the value that changes nothing where none is stored', () => {
    expect(['scaleX', 'scaleY', 'opacity', 'rotation'].map((name) => base(`textAnimator:a:${name}`))).toEqual([
      100, 100, 100, 0,
    ])
  })
})
