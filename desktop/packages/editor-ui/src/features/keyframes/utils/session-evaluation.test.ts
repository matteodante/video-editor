import { afterEach, describe, expect, it } from 'vitest'
import type { EvaluatedTransformSnapshot } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import { resolveAnimatedTransform } from './animated-transform-resolver'
import { resolveAnimatedCrop } from './animated-crop-resolver'
import {
  clearSessionEvaluationCache,
  getCachedSessionEvaluatedScalar,
  getCachedSessionEvaluatedTransform,
  getPropertyKeyframes,
  invalidateSessionEvaluations,
  resolveKeyframedScalarValue,
  seedSessionEvaluationCacheForTest,
} from './session-evaluation'

const baseTransform = {
  x: 10,
  y: 20,
  width: 200,
  height: 100,
  anchorX: 100,
  anchorY: 50,
  rotation: 0,
  opacity: 1,
  cornerRadius: 0,
}

describe('session-evaluation (#18)', () => {
  afterEach(() => {
    clearSessionEvaluationCache()
  })

  it('prefers authoritative Rust Session evaluated transforms and scalar properties (including post-expression values)', () => {
    const rustWorld: EvaluatedTransformSnapshot = {
      x: 420,
      y: 180,
      width: 240,
      height: 120,
      anchorX: 120,
      anchorY: 60,
      rotation: 45,
      opacity: 0.75,
      cornerRadius: 8,
    }
    const rustLocal: EvaluatedTransformSnapshot = {
      ...rustWorld,
      x: 350,
    }

    seedSessionEvaluationCacheForTest('clip-1', 15, {
      world: rustWorld,
      local: rustLocal,
      properties: {
        volume: -6.5,
        maskExpansion: 24,
      },
    })

    expect(getCachedSessionEvaluatedTransform('clip-1', 15, 'world')).toEqual(rustWorld)
    expect(getCachedSessionEvaluatedTransform('clip-1', 15, 'local')).toEqual(rustLocal)
    expect(getCachedSessionEvaluatedScalar('clip-1', 'volume', 15)).toBe(-6.5)
    expect(getCachedSessionEvaluatedScalar('clip-1', 'x', 15)).toBe(350)

    const keyframes: ItemKeyframes = {
      itemId: 'clip-1',
      properties: [
        {
          property: 'x',
          keyframes: [
            { id: 'k0', frame: 0, value: 0, easing: 'linear' },
            { id: 'k1', frame: 30, value: 100, easing: 'linear' },
          ],
        },
        {
          property: 'maskExpansion',
          keyframes: [
            { id: 'm0', frame: 0, value: 0, easing: 'linear' },
            { id: 'm1', frame: 30, value: 10, easing: 'linear' },
          ],
        },
      ],
      expressions: [
        {
          type: 'expression',
          targetProperty: 'x',
          source: 'value + 300',
          enabled: true,
        },
      ],
    }

    // Post-expression Rust value (350) beats pre-expression keyframe midpoint (50).
    expect(
      resolveKeyframedScalarValue(getPropertyKeyframes(keyframes, 'x'), 15, 10, {
        itemId: 'clip-1',
        property: 'x',
        globalFrame: 15,
      }),
    ).toBe(350)
    expect(
      resolveKeyframedScalarValue(getPropertyKeyframes(keyframes, 'maskExpansion'), 15, 0, {
        itemId: 'clip-1',
        property: 'maskExpansion',
        globalFrame: 15,
      }),
    ).toBe(24)

    const resolved = resolveAnimatedTransform(baseTransform, keyframes, 15, {
      globalFrame: 15,
      canvas: { width: 1920, height: 1080, fps: 30 },
      getItem: () => undefined,
      getKeyframes: () => keyframes,
    })
    expect(resolved).toEqual(rustLocal)
  })

  it('falls back to stored keyframe endpoints and hold/linear bounds when no Rust Session entry is cached', () => {
    const kfs = [
      { id: 'k0', frame: 0, value: 10, easing: 'linear' as const },
      { id: 'k1', frame: 20, value: 50, easing: 'hold' as const },
      { id: 'k2', frame: 40, value: 90, easing: 'linear' as const },
    ]

    expect(resolveKeyframedScalarValue([], 10, 7)).toBe(7)
    expect(resolveKeyframedScalarValue(kfs, -5, 7)).toBe(10)
    expect(resolveKeyframedScalarValue(kfs, 10, 7)).toBe(30)
    expect(resolveKeyframedScalarValue(kfs, 30, 7)).toBe(50)
    expect(resolveKeyframedScalarValue(kfs, 60, 7)).toBe(90)
  })

  it('merges disjoint property evaluations at the same frame and clears on invalidateSessionEvaluations', () => {
    seedSessionEvaluationCacheForTest('clip-1', 25, {
      world: baseTransform,
      local: baseTransform,
      properties: { cropLeft: 128 },
    })
    seedSessionEvaluationCacheForTest('clip-1', 25, {
      world: baseTransform,
      local: baseTransform,
      properties: { framingX: 0.35 },
    })

    expect(getCachedSessionEvaluatedScalar('clip-1', 'cropLeft', 25)).toBe(128)
    expect(getCachedSessionEvaluatedScalar('clip-1', 'framingX', 25)).toBe(0.35)

    invalidateSessionEvaluations()
    expect(getCachedSessionEvaluatedScalar('clip-1', 'cropLeft', 25)).toBeNull()
    expect(getCachedSessionEvaluatedScalar('clip-1', 'framingX', 25)).toBeNull()
  })

  it('resolves animated crop against globalFrame for clips with nonzero start frame', () => {
    const keyframes: ItemKeyframes = {
      itemId: 'clip-offset',
      properties: [
        {
          property: 'cropLeft',
          keyframes: [
            { id: 'k0', frame: 0, value: 0, easing: 'ease-in' },
            { id: 'k1', frame: 20, value: 200, easing: 'linear' },
          ],
        },
      ],
    }

    // Clip starts at global frame 100; relative frame 10 corresponds to global frame 110.
    // Linear midpoint would be 100px, while ease-in evaluated by Rust at globalFrame=110 is 25px.
    seedSessionEvaluationCacheForTest('clip-offset', 110, {
      world: baseTransform,
      local: baseTransform,
      properties: { cropLeft: 25 },
    })

    const resolved = resolveAnimatedCrop(undefined, keyframes, 10, { width: 1000, height: 500 }, 110)
    expect(resolved?.left).toBeCloseTo(0.025, 6)
  })
})
