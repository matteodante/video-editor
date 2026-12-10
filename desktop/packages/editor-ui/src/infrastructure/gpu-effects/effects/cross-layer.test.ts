import { describe, expect, it } from 'vitest'
import { getGpuEffect, getGpuEffectDefaultParams, isColorGradeEffectType } from '../registry'

const CROSS_LAYER_EFFECTS = [
  'gpu-displacement-map',
  'gpu-set-matte',
  'gpu-compound-blur',
  'gpu-calculations',
] as const

describe('cross-layer GPU effects', () => {
  it('registers each effect with its contract defaults and no layer selected', () => {
    expect(getGpuEffectDefaultParams('gpu-displacement-map')).toEqual({
      layer: '',
      horizontalSource: 'luminance',
      verticalSource: 'luminance',
      maxHorizontal: 20,
      maxVertical: 20,
      wrap: false,
    })
    expect(getGpuEffectDefaultParams('gpu-set-matte')).toEqual({
      layer: '',
      channel: 'alpha',
      invert: false,
    })
    expect(getGpuEffectDefaultParams('gpu-compound-blur')).toEqual({
      layer: '',
      maxBlur: 20,
      invert: false,
    })
    expect(getGpuEffectDefaultParams('gpu-calculations')).toEqual({
      layer: '',
      mode: 'normal',
      opacity: 1,
      preserveTransparency: false,
    })
  })

  it('offers the contract option lists and numeric ranges', () => {
    const displacement = getGpuEffect('gpu-displacement-map')!
    const sources = ['luminance', 'red', 'green', 'blue', 'alpha', 'off']
    expect(displacement.params.horizontalSource?.options?.map((o) => o.value)).toEqual(sources)
    expect(displacement.params.verticalSource?.options?.map((o) => o.value)).toEqual(sources)
    expect(displacement.params.maxHorizontal).toMatchObject({ min: -500, max: 500 })
    expect(displacement.params.maxVertical).toMatchObject({ min: -500, max: 500 })
    expect(getGpuEffect('gpu-set-matte')!.params.channel?.options?.map((o) => o.value)).toEqual([
      'alpha',
      'luminance',
      'red',
      'green',
      'blue',
    ])
    expect(getGpuEffect('gpu-compound-blur')!.params.maxBlur).toMatchObject({ min: 0, max: 200 })
    const calculations = getGpuEffect('gpu-calculations')!
    expect(calculations.params.mode?.options?.map((o) => o.value)).toEqual([
      'normal',
      'add',
      'multiply',
      'screen',
      'overlay',
      'difference',
      'lighten',
      'darken',
      'subtract',
    ])
    expect(calculations.params.opacity).toMatchObject({ min: 0, max: 1 })
  })

  it('animates only number params and keeps every effect out of the colour grade route', () => {
    for (const id of CROSS_LAYER_EFFECTS) {
      const definition = getGpuEffect(id)!
      expect(definition.params.layer?.type).toBe('layer')
      expect(isColorGradeEffectType(id)).toBe(false)
      for (const [key, param] of Object.entries(definition.params)) {
        expect([key, param.animatable === true]).toEqual([key, param.type === 'number'])
      }
    }
  })

  it('packs uniforms that fill the declared buffer', () => {
    for (const id of CROSS_LAYER_EFFECTS) {
      const definition = getGpuEffect(id)!
      const packed = definition.packUniforms(getGpuEffectDefaultParams(id), 640, 360)
      expect(packed?.byteLength).toBe(definition.uniformSize)
    }
  })

  it('packs select values as the shader indices and switches the displacement axis off', () => {
    const displacement = getGpuEffect('gpu-displacement-map')!
    const packed = displacement.packUniforms(
      { ...getGpuEffectDefaultParams('gpu-displacement-map'), horizontalSource: 'off', verticalSource: 'green', wrap: true },
      640,
      360,
    )!
    expect(Array.from(packed.slice(0, 5))).toEqual([5, 2, 20, 20, 1])
    const calculations = getGpuEffect('gpu-calculations')!
    const modes = calculations.params.mode!.options!.map(
      (option) => calculations.packUniforms({ mode: option.value, opacity: 0.5 }, 1, 1)![0],
    )
    expect(modes).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8])
  })
})
