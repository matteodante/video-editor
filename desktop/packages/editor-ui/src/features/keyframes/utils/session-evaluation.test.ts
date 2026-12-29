import { afterEach, describe, expect, it, vi } from 'vitest'
import type { EvaluatedItemAtFrame, EvaluatedTransformSnapshot } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { resolveItemTransformAtFrame } from '@/infrastructure/composition/frame-scene'
import { normalizeCropSettings } from '@/shared/utils/media-crop'
import { resolveAnimatedTransform } from './animated-transform-resolver'
import { resolveAnimatedCrop } from './animated-crop-resolver'
import {
  clearSessionEvaluationCache,
  createLivePreviewEvaluator,
  getCachedSessionEvaluatedScalar,
  getCachedSessionEvaluatedTransform,
  getPropertyKeyframes,
  invalidateSessionEvaluations,
  observeSessionEvaluationCacheForTest,
  requestItemsEvaluationBatch,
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

  it.each([false, true])('pins a scaled pivot and applies the motion layer once (cached=%s)', (cached) => {
    const item: TimelineItem = {
      id: 'clip-pivot', type: 'image', src: '', from: 30, durationInFrames: 100,
      label: 'Clip', trackId: 'v1', transform: { ...baseTransform, anchorX: 40 },
      motionLayers: [{
        id: 'layer', name: 'Push', enabled: true, source: 'built-in-preset', sourcePresetId: 'push',
        tracks: [{ property: 'x', blend: 'add', keyframes: [
          { id: 'push', frame: 0, value: 15, easing: 'linear' },
        ] }],
      }],
    }
    const keyframes: ItemKeyframes = {
      itemId: item.id, properties: [], vectorProperties: [{
        property: 'scale', keyframes: [
          { id: 'scale', frame: 0, value: { x: 200, y: 200 }, easing: 'linear' },
        ],
      }],
    }
    // Rust evaluates X = 10 + (40 - 100) - (80 - 200) + 15.
    const local = { ...baseTransform, width: 400, height: 200, x: 85, anchorX: 80, anchorY: 100 }
    if (cached) seedSessionEvaluationCacheForTest(item.id, 50, { world: local, local, properties: {} })
    const actual = resolveItemTransformAtFrame(item, {
      canvas: { width: 1920, height: 1080, fps: 30 }, frame: 50, keyframes,
      getItem: () => item, getKeyframes: () => keyframes,
    })
    expect(actual).toMatchObject(local)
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
      flipHorizontal: true,
      flipVertical: false,
      opacity: 0.75,
      cornerRadius: 8,
    }
    const rustLocal: EvaluatedTransformSnapshot = {
      ...rustWorld,
      x: 350,
      flipHorizontal: false,
      flipVertical: true,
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

  it('clamps the two crop edges only after replacing both animated values', () => {
    const crop = resolveAnimatedCrop(
      { right: 0.5 },
      {
        itemId: 'moving',
        properties: [
          { property: 'cropLeft', keyframes: [{ id: 'a', frame: 5, value: 240, easing: 'linear' }] },
          { property: 'cropRight', keyframes: [{ id: 'b', frame: 5, value: 16, easing: 'linear' }] },
        ],
      },
      5,
      { width: 320, height: 180 },
    )
    expect(crop).toMatchObject({ left: 0.75, right: 0.05 })
  })

  it('keeps base softness when only a keyframe supplies a visible edge', () => {
    const crop = resolveAnimatedCrop(
      normalizeCropSettings({ softness: -0.1 }),
      {
        itemId: 'feathered',
        properties: [
          { property: 'cropLeft', keyframes: [{ id: 'a', frame: 5, value: 64, easing: 'linear' }] },
        ],
      },
      5,
      { width: 320, height: 180 },
    )
    expect(crop).toMatchObject({ left: 0.2, softness: -0.1 })
  })

  it('keeps an oversize pair of equal animated edges centered', () => {
    const crop = resolveAnimatedCrop(
      { left: 0.1, right: 0.2, bottom: 0.05, softness: 0.1 },
      {
        itemId: 'oversize',
        properties: [
          { property: 'cropLeft', keyframes: [{ id: 'a', frame: 10, value: 150, easing: 'linear' }] },
          { property: 'cropRight', keyframes: [{ id: 'b', frame: 10, value: 150, easing: 'linear' }] },
        ],
      },
      10,
      { width: 160, height: 90 },
    )
    expect(crop?.left).toBeCloseTo(0.999 / 2, 12)
    expect(crop?.right).toBeCloseTo(0.999 / 2, 12)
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

  it('delivers intermediate live preview replies during continuous drags while discarding cleared or out-of-scope replies', async () => {
    const received: number[] = []
    const evaluator = createLivePreviewEvaluator((_key, value) => {
      received.push(Number(value.properties.x))
    })
    const makeResult = (x: number) => ({
      world: { ...baseTransform, flipHorizontal: false, flipVertical: false },
      local: { ...baseTransform, flipHorizontal: false, flipVertical: false },
      properties: { x },
    })

    let resolve1!: (v: ReturnType<typeof makeResult>) => void
    let resolve2!: (v: ReturnType<typeof makeResult>) => void
    let resolve3!: (v: ReturnType<typeof makeResult>) => void

    const key = 'root::cam-1@20'
    const scope = `${key}\u0001x`
    evaluator.sync(true, scope)

    // First drag move enters flight; moves 2 and 3 arrive before IPC 1 finishes (IPC > 16ms).
    evaluator.enqueue(key, scope, () => new Promise((r) => { resolve1 = r }))
    evaluator.enqueue(key, scope, () => new Promise((r) => { resolve2 = r }))
    evaluator.enqueue(key, scope, () => new Promise((r) => { resolve3 = r }))

    // Reply 1 MUST still be delivered even though moves 2 and 3 arrived while it was in flight.
    const flush = () => new Promise<void>((r) => setTimeout(r, 0))
    resolve1(makeResult(120))
    await flush()
    expect(received).toEqual([120])

    // Coalescing drops intermediate queued move 2 and runs latest move 3.
    expect(resolve2).toBeUndefined()
    resolve3(makeResult(340))
    await flush()
    expect(received).toEqual([120, 340])

    // Once preview is cleared (mouse-up) and a rapid second drag starts on the same scope,
    // any still-in-flight reply from the first drag MUST be discarded by epoch mismatch!
    let resolveDrag1Late!: (v: ReturnType<typeof makeResult>) => void
    let resolveDrag2!: (v: ReturnType<typeof makeResult>) => void
    evaluator.enqueue(key, scope, () => new Promise((r) => { resolveDrag1Late = r }))
    evaluator.sync(false, scope)
    evaluator.sync(true, scope)
    evaluator.enqueue(key, scope, () => new Promise((r) => { resolveDrag2 = r }))
    resolveDrag1Late(makeResult(999))
    await flush()
    expect(received).toEqual([120, 340])
    resolveDrag2(makeResult(410))
    await flush()
    expect(received).toEqual([120, 340, 410])
  })

  it('batches multi-select evaluation into one evaluateItemsAtFrame RPC and one store update', async () => {
    const makeEval = (x: number): EvaluatedItemAtFrame => ({
      world: { ...baseTransform, x, flipHorizontal: false, flipVertical: false },
      local: { ...baseTransform, x, flipHorizontal: false, flipVertical: false },
      properties: { x },
    })

    const evaluateItemAtFrame = vi.fn()
    const evaluateItemsAtFrame = vi.fn(async (ids: readonly string[]) => {
      const out: Record<string, EvaluatedItemAtFrame> = {}
      ids.forEach((id, idx) => {
        out[id] = makeEval(100 + idx * 10)
      })
      return out
    })

    let storeUpdates = 0
    const observer = observeSessionEvaluationCacheForTest(() => {
      storeUpdates += 1
    })
    try {
      const ids = ['a', 'b', 'c', 'd', 'e', 'a']
      requestItemsEvaluationBatch(
        { evaluateItemAtFrame, evaluateItemsAtFrame } as never,
        null,
        ids,
        42,
        ['x'],
        'x',
        observer.generation,
      )
      await new Promise((r) => setTimeout(r, 0))

      expect(evaluateItemAtFrame).not.toHaveBeenCalled()
      expect(evaluateItemsAtFrame).toHaveBeenCalledTimes(1)
      expect(evaluateItemsAtFrame).toHaveBeenCalledWith(['a', 'b', 'c', 'd', 'e'], 42, ['x'], null)
      expect(storeUpdates).toBe(1)

      expect(getCachedSessionEvaluatedScalar('a', 'x', 42)).toBe(100)
      expect(getCachedSessionEvaluatedScalar('e', 'x', 42)).toBe(140)

      // Repeat request for the same frame + props hits the cache without extra RPCs.
      requestItemsEvaluationBatch(
        { evaluateItemAtFrame, evaluateItemsAtFrame } as never,
        null,
        ['a', 'c', 'e'],
        42,
        ['x'],
        'x',
        observer.generation,
      )
      await new Promise((r) => setTimeout(r, 0))
      expect(evaluateItemsAtFrame).toHaveBeenCalledTimes(1)
      expect(storeUpdates).toBe(1)
    } finally {
      observer.unsubscribe()
    }
  })
})
