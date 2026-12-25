import { describe, expect, it } from 'vitest'
import type { Keyframe, VectorKeyframe } from '@/types/keyframe'
import { clampPropertyValue, getPropertyValueLimits } from '../property-value-ranges'
import {
  copyScalarEase,
  copyVectorEase,
  formatEaseSummary,
  inferTemporalHandleLinkMode,
  pasteEaseToScalarKeyframes,
  pasteEaseToVectorKeyframes,
  updateCoupledBezierHandle,
  updateTemporalEaseHandle,
} from './graph-editor-model'
import { widenRangeToKeyframes } from './value-graph-editor/value-range-utils'

function makeScalarKf(id: string, frame: number, value: number, easing: Keyframe['easing'] = 'linear'): Keyframe {
  return { id, frame, value, easing }
}

function makeVectorKf(
  id: string,
  frame: number,
  x: number,
  y: number,
  temporalEase?: VectorKeyframe['temporalEase'],
): VectorKeyframe {
  return { id, frame, value: { x, y }, easing: 'linear', temporalEase }
}

describe('values beyond the usual range', () => {
  it('keeps places and turns as typed, and limits what has a limit', () => {
    expect(clampPropertyValue('x', 5457)).toBe(5457)
    expect(clampPropertyValue('rotation', 1080)).toBe(1080)
    expect(clampPropertyValue('rotationY', -720)).toBe(-720)
    expect(clampPropertyValue('z', -9000)).toBe(-9000)
    expect(clampPropertyValue('scaleX', 850)).toBe(850)
    expect(clampPropertyValue('opacity', 3)).toBe(1)
    expect(getPropertyValueLimits('volume')).toEqual({ min: -100, max: 24 })
    expect(getPropertyValueLimits('fontSize')).toEqual({ min: 1 })
    expect(getPropertyValueLimits('lineHeight')).toEqual({ min: 0.1 })
    expect(getPropertyValueLimits('strokeWidth')).toEqual({ min: 0 })
    expect(getPropertyValueLimits('cameraZoom')).toEqual({ min: 1 })
    expect(getPropertyValueLimits('trimPathStart')).toEqual({ min: 0, max: 100 })
    expect(getPropertyValueLimits('trimPathEnd')).toEqual({ min: 0, max: 100 })
  })

  it('draws the graph as tall as its keyframes', () => {
    const range = { min: -1000, max: 2000 }
    const inside = [makeScalarKf('a', 0, 10)]
    expect(widenRangeToKeyframes(range, inside)).toBe(range)
    const outside = [makeScalarKf('a', 0, -2541), makeScalarKf('b', 9, 5457)]
    expect(widenRangeToKeyframes(range, outside)).toEqual({ min: -2541, max: 5457 })
  })
})

describe('graph-editor-model', () => {
  it('copies scalar ease curve metadata and pastes across selected keyframes on any property', () => {
    const source: Keyframe = {
      id: 'kf-src',
      frame: 0,
      value: 0,
      easing: 'cubic-bezier',
      easingConfig: {
        type: 'cubic-bezier',
        bezier: { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 },
      },
    }
    const copied = copyScalarEase(source, 'broken')
    expect(copied.bezier).toEqual({ x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 })
    expect(copied.outgoingInfluence).toBeCloseTo(25, 3)
    expect(copied.incomingInfluence).toBeCloseTo(75, 3)
    expect(formatEaseSummary(copied)).toBe('cubic-bezier(0.25, 0.10, 0.25, 1.00)')

    const targets = [
      makeScalarKf('t1', 0, 10),
      makeScalarKf('t2', 30, 80),
      makeScalarKf('t3', 60, 100),
    ]
    const updates = pasteEaseToScalarKeyframes(targets, new Set(['t1', 't3']), copied)
    expect(updates).toHaveLength(2)
    expect(updates.map((u) => u.keyframeId)).toEqual(['t1', 't3'])
    expect(updates[0]?.easing).toBe('cubic-bezier')
    expect(updates[0]?.easingConfig?.bezier).toEqual(copied.bezier)
  })

  it('copies and pastes vector temporal ease proportionally to target segment speeds', () => {
    const sourceLane: VectorKeyframe[] = [
      makeVectorKf('v0', 0, 0, 0),
      makeVectorKf('v1', 30, 300, 0, {
        in: { speed: 150, influence: 60 },
        out: { speed: 600, influence: 40 },
      }),
      makeVectorKf('v2', 60, 600, 0),
    ]
    // Average speed on both segments is 300 px/s -> ratios 0.5 in, 2.0 out.
    const copied = copyVectorEase(sourceLane, 'v1', 30, 'broken')
    expect(copied).not.toBeNull()
    expect(copied!.incomingInfluence).toBeCloseTo(60, 3)
    expect(copied!.outgoingInfluence).toBeCloseTo(40, 3)
    expect(copied!.incomingSpeedRatio).toBeCloseTo(0.5, 4)
    expect(copied!.outgoingSpeedRatio).toBeCloseTo(2.0, 4)

    // Paste onto a faster 600 px/s target lane -> speeds scale proportionally to 300 and 1200!
    const targetLane: VectorKeyframe[] = [
      makeVectorKf('a0', 0, 0, 0),
      makeVectorKf('a1', 30, 600, 0),
      makeVectorKf('a2', 60, 1200, 0),
    ]
    const updates = pasteEaseToVectorKeyframes(targetLane, new Set(['a1']), copied!, 30)
    expect(updates).toHaveLength(1)
    expect(updates[0]?.temporalEase.in?.speed).toBeCloseTo(300, 2)
    expect(updates[0]?.temporalEase.in?.influence).toBeCloseTo(60, 2)
    expect(updates[0]?.temporalEase.out?.speed).toBeCloseTo(1200, 2)
    expect(updates[0]?.temporalEase.out?.influence).toBeCloseTo(40, 2)
  })

  it('supports locked continuity mirroring vs broken/Alt-drag independent Bézier handles', () => {
    const prev = { x1: 0.3, y1: 0.0, x2: 0.7, y2: 1.0 }
    const next = { x1: 0.4, y1: 0.0, x2: 0.6, y2: 1.0 }

    // Locked drag of outgoing handle updates incoming handle's slope continuously.
    const locked = updateCoupledBezierHandle({
      prevSegment: prev,
      nextSegment: next,
      side: 'out',
      newX: 0.5,
      newY: 0.25,
      linkMode: 'locked',
      altKey: false,
    })
    expect(locked.linkMode).toBe('locked')
    expect(locked.nextSegment?.x1).toBeCloseTo(0.5, 5)
    expect(locked.nextSegment?.y1).toBeCloseTo(0.25, 5)
    // Slope = 0.25 / 0.5 = 0.5; inSpan = 1 - 0.7 = 0.3 -> y2 = 1 - 0.5 * 0.3 = 0.85.
    expect(locked.prevSegment?.y2).toBeCloseTo(0.85, 5)

    // Alt-drag breaks lock and leaves opposite handle completely untouched.
    const altBroken = updateCoupledBezierHandle({
      prevSegment: prev,
      nextSegment: next,
      side: 'out',
      newX: 0.5,
      newY: 0.25,
      linkMode: 'locked',
      altKey: true,
    })
    expect(altBroken.linkMode).toBe('broken')
    expect(altBroken.prevSegment).toEqual(prev)
    expect(altBroken.nextSegment?.x1).toBeCloseTo(0.5, 5)
    expect(altBroken.nextSegment?.y1).toBeCloseTo(0.25, 5)
  })

  it('supports locked vs broken temporal speed handles and detects continuity', () => {
    const fallbackIn = { speed: 200, influence: 33.33 }
    const fallbackOut = { speed: 200, influence: 33.33 }

    const locked = updateTemporalEaseHandle({
      current: undefined,
      incomingFallback: fallbackIn,
      outgoingFallback: fallbackOut,
      side: 'out',
      field: 'speed',
      value: 450,
      hasPrevious: true,
      hasNext: true,
      linkMode: 'locked',
      altKey: false,
    })
    expect(locked.linkMode).toBe('locked')
    expect(locked.temporalEase.in?.speed).toBe(450)
    expect(locked.temporalEase.out?.speed).toBe(450)
    expect(
      inferTemporalHandleLinkMode(locked.temporalEase.in!, locked.temporalEase.out!, true, true),
    ).toBe('locked')

    const broken = updateTemporalEaseHandle({
      current: locked.temporalEase,
      incomingFallback: fallbackIn,
      outgoingFallback: fallbackOut,
      side: 'out',
      field: 'speed',
      value: 100,
      hasPrevious: true,
      hasNext: true,
      linkMode: 'locked',
      altKey: true,
    })
    expect(broken.linkMode).toBe('broken')
    expect(broken.temporalEase.in?.speed).toBe(450)
    expect(broken.temporalEase.out?.speed).toBe(100)
    expect(
      inferTemporalHandleLinkMode(broken.temporalEase.in!, broken.temporalEase.out!, true, true),
    ).toBe('broken')
  })
})
