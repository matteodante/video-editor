import { describe, expect, it } from 'vitest'
import type { ItemEffect, VisualEffect } from '@/types/effects'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { applyGradePresetToEffectStack, snapshotGradeAtFrame } from './grade-presets'

function effect(gpuEffectType: string): VisualEffect {
  return { type: 'gpu-effect', gpuEffectType, params: { amount: 0.6 } }
}

function entry(id: string, type: string): ItemEffect {
  return { id, enabled: true, effect: effect(type) }
}

describe('applying a saved grade', () => {
  const blur = entry('blur', 'gpu-gaussian-blur')
  const grain = entry('grain', 'gpu-grain')
  const stack = [entry('first', 'gpu-exposure'), blur, entry('second', 'gpu-curves'), grain]

  it('saves the evaluated value of an animated grade and excludes disabled and non-grade effects', async () => {
    const item = makeTimelineVideoItem({ id: 'clip', from: 60, effects: [
      { ...entry('first', 'gpu-color-wheels'), effect: {
        type: 'gpu-effect', gpuEffectType: 'gpu-color-wheels', params: { exposure: 0.1 },
      } },
      blur, { ...entry('off', 'gpu-color-wheels'), enabled: false },
    ] })
    const property = 'effect:gpu-color-wheels:first:exposure'
    const effects = await snapshotGradeAtFrame(item, {
      itemId: item.id,
      properties: [{ property, keyframes: [
        { id: 'a', frame: 0, value: 0, easing: 'ease-in' },
        { id: 'b', frame: 20, value: 2, easing: 'linear' },
      ] }],
    }, 70, async (properties, frame) => {
      expect(frame).toBe(70)
      expect(properties).toEqual([property])
      return { world: null, local: null, properties: { [property]: 0.625 } }
    })
    expect(effects).toHaveLength(1)
    expect(effects[0]!.params.exposure).toBe(0.625)
    expect(item.effects![0]!.effect.params.exposure).toBe(0.1)
  })

  it('keeps color corrections on the same side of each spatial effect', () => {
    const preset = [effect('gpu-color-wheels'), effect('gpu-curves')]
    let id = 0
    const next = applyGradePresetToEffectStack(stack, preset, () => String(++id))
    expect(next.map((fx) => fx.id)).toEqual(['1', 'blur', '2', 'grain'])
    expect(next[1]).toBe(blur)
    expect(next[3]).toBe(grain)
    expect(next[0]!.effect.params).not.toBe(preset[0]!.params)
    expect(stack.map((fx) => fx.id)).toEqual(['first', 'blur', 'second', 'grain'])
  })

  it('resolves the playhead relative to the clip when no session sample is available', async () => {
    const item = makeTimelineVideoItem({ id: 'later', from: 60, effects: [entry('first', 'gpu-exposure')] })
    const effects = await snapshotGradeAtFrame(item, {
      itemId: item.id,
      properties: [{ property: 'effect:gpu-exposure:first:exposure', keyframes: [
        { id: 'a', frame: 0, value: 0, easing: 'linear' },
        { id: 'b', frame: 20, value: 2, easing: 'linear' },
      ] }],
    }, 70, async () => null)
    expect(effects[0]!.params.exposure).toBe(1)
  })

  it('inserts extra corrections at the last color slot and removes unused slots', () => {
    const preset = [effect('gpu-saturation'), effect('gpu-temperature'), effect('gpu-invert')]
    const replace = (count: number) => applyGradePresetToEffectStack(stack, preset.slice(0, count))
      .map((fx) => fx.effect.gpuEffectType)
    expect(replace(1)).toEqual(['gpu-saturation', 'gpu-gaussian-blur', 'gpu-grain'])
    expect(replace(3)).toEqual([
      'gpu-saturation', 'gpu-gaussian-blur', 'gpu-temperature', 'gpu-invert', 'gpu-grain',
    ])
  })

  it('appends the first grade and ignores unrelated presets', () => {
    expect(applyGradePresetToEffectStack([blur], [effect('gpu-curves')])[0]).toBe(blur)
    expect(applyGradePresetToEffectStack(stack, [grain.effect])).toEqual(stack)
  })
})
