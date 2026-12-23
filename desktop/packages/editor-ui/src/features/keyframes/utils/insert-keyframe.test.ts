import { describe, expect, it } from 'vitest'
import { applyEasing, applyEasingConfig } from '@/shared/utils/easing'
import type { Keyframe } from '@/types/keyframe'
import { insertKeyframe } from './insert-keyframe'

function valueAt(lane: readonly Keyframe[], frame: number): number {
  const index = lane.findIndex((key, i) => key.frame <= frame && frame < lane[i + 1]!.frame)
  const from = lane[index]!
  const to = lane[index + 1]!
  const ratio = (frame - from.frame) / (to.frame - from.frame)
  const eased = from.easingConfig
    ? applyEasingConfig(ratio, from.easingConfig)
    : applyEasing(ratio, from.easing)
  return from.value + (to.value - from.value) * eased
}

function lane(easing: Partial<Keyframe>): Keyframe[] {
  return [
    { id: 'a', frame: 0, value: 0, easing: 'linear', ...easing },
    { id: 'b', frame: 100, value: 200, easing: 'linear' },
  ]
}

const added = (frame: number, value: number): Keyframe => ({
  id: 'new',
  frame,
  value,
  easing: 'linear',
})

describe('insertKeyframe', () => {
  const overshoot = { x1: 0.34, y1: 1.56, x2: 0.64, y2: 1 }
  it.each<[string, Partial<Keyframe>, number]>([
    ['a bezier', { easing: 'cubic-bezier', easingConfig: { type: 'cubic-bezier', bezier: { x1: 0.8, y1: 0.1, x2: 0.2, y2: 0.9 } } }, 0.05],
    ['an overshoot', { easing: 'cubic-bezier', easingConfig: { type: 'cubic-bezier', bezier: overshoot } }, 0.05],
    ['ease in', { easing: 'ease-in' }, 0.05],
    ['ease out', { easing: 'ease-out' }, 0.05],
    // The engine's own curve is two parabolas, which no single bezier matches exactly.
    ['ease in and out', { easing: 'ease-in-out' }, 3],
  ])('leaves the motion of %s as it was', (_name, easing, tolerance) => {
    const before = lane(easing)
    for (const cut of [20, 50, 77]) {
      const after = insertKeyframe(before, added(cut, valueAt(before, cut)), false)
      expect(after.map((key) => key.id)).toEqual(['a', 'new', 'b'])
      for (let frame = 0; frame < 100; frame += 1) {
        expect(Math.abs(valueAt(after, frame) - valueAt(before, frame))).toBeLessThan(tolerance)
      }
    }
  })

  it('keeps holding when it lands on a hold', () => {
    const after = insertKeyframe(lane({ easing: 'hold' }), added(40, 90), false)
    expect(after.map((key) => key.easing)).toEqual(['hold', 'hold', 'linear'])
  })

  it('leaves the neighbours alone when the easing was chosen', () => {
    const before = lane({ easing: 'ease-in' })
    const after = insertKeyframe(before, { ...added(50, 10), easing: 'ease-out' }, true)
    expect(after[0]).toBe(before[0])
    expect(after[1]!.easing).toBe('ease-out')
  })

  it('changes only the value of a key already at the frame', () => {
    const before = lane({ easing: 'ease-in' })
    const after = insertKeyframe(before, added(0, 70), false)
    expect(after[0]).toMatchObject({ id: 'a', value: 70, easing: 'ease-in' })
  })

  it('does not touch a segment with speed handles', () => {
    const before = [
      { ...lane({ easing: 'ease-in' })[0]!, temporalEase: { out: { influence: 50, speed: 1 } } },
      lane({})[1]!,
    ]
    expect(insertKeyframe(before, added(50, 10), false)[0]).toBe(before[0])
  })
})
