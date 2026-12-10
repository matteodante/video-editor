import { describe, expect, it } from 'vitest'
import type { AudioAutomationPoint } from '@/types/audio'
import { buildLanePath, LANE_INSET_PX, laneFraction } from './lane-path'

const point = (frame: number, value: number, easing: AudioAutomationPoint['easing'] = 'linear') => ({
  frame,
  value,
  easing,
})
// 10 px per frame, a 106 px row: values map onto 100 px between the insets.
const toPx = (frame: number) => frame * 10
const HEIGHT = 100 + LANE_INSET_PX * 2

describe('automation lane path', () => {
  it('puts pan centre mid-row and full left at the bottom', () => {
    expect(laneFraction('pan', 0)).toBe(0.5)
    expect(laneFraction('pan', -1)).toBe(0)
    expect(laneFraction('pan', 2)).toBe(1)
  })

  it('draws keyframes in frame order at frame-aligned x', () => {
    const path = buildLanePath('pan', [point(20, -1), point(0, 1), point(10, 0)], toPx, HEIGHT)
    expect(path?.points).toBe('0.0,3.0 100.0,53.0 200.0,103.0')
    expect(path).toMatchObject({ firstX: 0, firstY: 3, lastX: 200, lastY: 103 })
  })

  it('steps after a hold keyframe instead of ramping', () => {
    const path = buildLanePath('pan', [point(0, 1, 'hold'), point(10, -1)], toPx, HEIGHT)
    expect(path?.points).toBe('0.0,3.0 100.0,3.0 100.0,103.0')
  })

  it('draws nothing for an empty lane', () => {
    expect(buildLanePath('volume', [], toPx, HEIGHT)).toBeNull()
  })
})
