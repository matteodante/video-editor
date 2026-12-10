import { describe, expect, it } from 'vitest'
import type { AudioAutomationPoint } from '@/types/audio'
import { applyAutomationEasing, buildLanePath, LANE_INSET_PX, laneFraction } from './lane-path'

const point = (
  frame: number,
  value: number,
  easing: AudioAutomationPoint['easing'] = 'linear',
  easingConfig?: AudioAutomationPoint['easingConfig'],
): AudioAutomationPoint => ({
  frame,
  value,
  easing,
  ...(easingConfig ? { easingConfig } : {}),
})
// 10 px per frame, a 106 px row: values map onto 100 px between the insets.
const toPx = (frame: number) => frame * 10
const HEIGHT = 100 + LANE_INSET_PX * 2

function parsePoints(points: string): Array<{ x: number; y: number }> {
  return points.split(' ').map((pair) => {
    const [x, y] = pair.split(',').map(Number)
    return { x: x ?? 0, y: y ?? 0 }
  })
}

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

  it('samples ease-in, ease-out, and ease-in-out segments along Rust quadratic curves', () => {
    // Pan -1 (y=103) to +1 (y=3) over 10 frames (x=0..100).
    // At t=0.5: linear would be y=53; ease-in gives t^2=0.25 -> y=78; ease-out gives 0.75 -> y=28.
    const easeInPath = buildLanePath('pan', [point(0, -1, 'ease-in'), point(10, 1)], toPx, HEIGHT)
    expect(easeInPath).not.toBeNull()
    const easeInPts = parsePoints(easeInPath!.points)
    expect(easeInPts.length).toBeGreaterThan(2)
    const midIn = easeInPts.find((p) => Math.abs(p.x - 50) < 0.05)
    expect(midIn).toBeDefined()
    expect(midIn!.y).toBeCloseTo(LANE_INSET_PX + (1 - 0.25) * 100, 1)

    const easeOutPath = buildLanePath('pan', [point(0, -1, 'ease-out'), point(10, 1)], toPx, HEIGHT)
    const easeOutPts = parsePoints(easeOutPath!.points)
    const midOut = easeOutPts.find((p) => Math.abs(p.x - 50) < 0.05)
    expect(midOut).toBeDefined()
    expect(midOut!.y).toBeCloseTo(LANE_INSET_PX + (1 - 0.75) * 100, 1)

    // ease-in-out: at t=0.25 -> 2*0.25^2 = 0.125 (not linear 0.25); at t=0.5 -> 0.5; at t=0.75 -> 0.875.
    const easeInOutPath = buildLanePath(
      'pan',
      [point(0, -1, 'ease-in-out'), point(10, 1)],
      toPx,
      HEIGHT,
    )
    const easeInOutPts = parsePoints(easeInOutPath!.points)
    expect(easeInOutPts.length).toBeGreaterThan(2)
    // Verify every sample matches Rust's exact ease-in-out formula at its normalized step t.
    easeInOutPts.forEach((sample, idx) => {
      const t = idx / (easeInOutPts.length - 1)
      const expectedEased = t < 0.5 ? 2 * t * t : -1 + (4 - 2 * t) * t
      const expectedY = LANE_INSET_PX + (1 - expectedEased) * 100
      expect(sample.x).toBeCloseTo(t * 100, 1)
      expect(sample.y).toBeCloseTo(expectedY, 1)
    })
  })

  it('samples cubic-bezier and spring curves matching Rust keyframes evaluator', () => {
    // Custom steep cubic-bezier (0.1, 0.9, 0.2, 1.0): rises much faster than linear at t=0.5.
    const bezierConfig = {
      type: 'cubic-bezier' as const,
      bezier: { x1: 0.1, y1: 0.9, x2: 0.2, y2: 1.0 },
    }
    const bezierPath = buildLanePath(
      'pan',
      [point(0, -1, 'cubic-bezier', bezierConfig), point(10, 1)],
      toPx,
      HEIGHT,
    )
    const bezierPts = parsePoints(bezierPath!.points)
    expect(bezierPts.length).toBeGreaterThan(2)
    const midBezier = bezierPts.find((p) => Math.abs(p.x - 50) < 0.05)
    expect(midBezier).toBeDefined()
    const expectedMidEased = applyAutomationEasing(0.5, 'cubic-bezier', bezierConfig)
    expect(expectedMidEased).toBeGreaterThan(0.9)
    expect(midBezier!.y).toBeCloseTo(LANE_INSET_PX + (1 - expectedMidEased) * 100, 1)

    // Spring curve (underdamped): samples overshoot or curve smoothly and match applyAutomationEasing.
    const springConfig = {
      type: 'spring' as const,
      spring: { tension: 200, friction: 10, mass: 1 },
    }
    const springPath = buildLanePath(
      'pan',
      [point(0, -0.5, 'spring', springConfig), point(10, 0.5)],
      toPx,
      HEIGHT,
    )
    const springPts = parsePoints(springPath!.points)
    expect(springPts.length).toBeGreaterThanOrEqual(17)
    springPts.forEach((sample, idx) => {
      const t = idx / (springPts.length - 1)
      const eased = applyAutomationEasing(t, 'spring', springConfig)
      const val = -0.5 + 1.0 * eased
      const expectedY = LANE_INSET_PX + (1 - laneFraction('pan', val)) * 100
      expect(sample.x).toBeCloseTo(t * 100, 1)
      expect(sample.y).toBeCloseTo(expectedY, 1)
    })
    // Underdamped spring overshoots target 0.5 before settling at endpoint 0.5.
    const endY = LANE_INSET_PX + (1 - laneFraction('pan', 0.5)) * 100
    expect(springPts.some((p) => p.y < endY - 1)).toBe(true)
  })

  it('respects easingConfig.type override on hold and volume lanes', () => {
    const path = buildLanePath(
      'volume',
      [point(0, -60, 'linear', { type: 'ease-in' }), point(10, 12)],
      toPx,
      HEIGHT,
    )
    const pts = parsePoints(path!.points)
    const mid = pts.find((p) => Math.abs(p.x - 50) < 0.05)
    expect(mid).toBeDefined()
    // At t=0.5, ease-in gives value = -60 + 72 * 0.25 = -42 dB -> fraction 0.25 -> y = 78.0.
    expect(mid!.y).toBeCloseTo(78.0, 1)
  })
})
