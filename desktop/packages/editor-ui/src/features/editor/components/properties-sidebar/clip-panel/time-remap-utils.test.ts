import { describe, expect, it } from 'vitest'
import type { CompositionItem } from '@/types/timeline'
import { clampNestedTime, getNestedDurationSeconds, getNestedTimeAtFrame } from './time-remap-utils'

function compItem(overrides: Partial<CompositionItem> = {}): CompositionItem {
  return {
    id: 'c1',
    type: 'composition',
    trackId: 't1',
    label: 'Nested',
    compositionId: 'comp-1',
    compositionWidth: 1920,
    compositionHeight: 1080,
    from: 100,
    durationInFrames: 120,
    ...overrides,
  }
}

const COMP = { fps: 30, durationInFrames: 300 }

describe('nested time at the playhead', () => {
  it('starts at the nested source start and advances one nested second per second', () => {
    expect(getNestedTimeAtFrame(compItem(), COMP, 30, 100)).toBe(0)
    expect(getNestedTimeAtFrame(compItem(), COMP, 30, 160)).toBe(2)
    expect(getNestedTimeAtFrame(compItem({ sourceStart: 45 }), COMP, 30, 130)).toBe(2.5)
  })

  it('scales the elapsed time by the clip speed', () => {
    expect(getNestedTimeAtFrame(compItem({ speed: 2 }), COMP, 30, 130)).toBe(2)
    expect(getNestedTimeAtFrame(compItem({ speed: 0.5, sourceStart: 30 }), COMP, 30, 160)).toBe(2)
  })

  it('converts timeline frames to nested time when the frame rates differ', () => {
    const comp24 = { fps: 24, durationInFrames: 240 }
    expect(getNestedTimeAtFrame(compItem(), comp24, 60, 190)).toBe(1.5)
    expect(getNestedTimeAtFrame(compItem({ sourceStart: 12 }), comp24, 60, 160)).toBe(1.5)
  })

  it('reads the first or last clip frame when the playhead is outside the clip', () => {
    expect(getNestedTimeAtFrame(compItem({ sourceStart: 15 }), COMP, 30, 0)).toBe(0.5)
    expect(getNestedTimeAtFrame(compItem(), COMP, 30, 1000)).toBeCloseTo(119 / 30)
  })

  it('clamps to the last frame of the nested composition', () => {
    const short = { fps: 30, durationInFrames: 31 }
    expect(getNestedDurationSeconds(short)).toBe(1)
    expect(getNestedTimeAtFrame(compItem({ sourceStart: 20 }), short, 30, 200)).toBe(1)
    expect(clampNestedTime(-3, short)).toBe(0)
    expect(clampNestedTime(0.4, short)).toBe(0.4)
  })
})
