import { describe, expect, it } from 'vitest'
import {
  DELIVERY_PRESETS,
  codecSupportsAlpha,
  getDeliveryPreset,
  matchingDeliveryPreset,
  isDeliveryPresetId,
  isImageSequenceCodec,
  resolveDeliveryAudioCodec,
  resolveDeliveryOutputExtension,
} from './alpha-delivery'

describe('alpha-delivery presets and helpers', () => {
  it('exposes all PR-23 delivery presets with valid extensions and audio codecs', () => {
    const ids = DELIVERY_PRESETS.map((p) => p.id)
    expect(ids).toEqual([
      'prores-4444-alpha',
      'webm-vp9-alpha',
      'openexr-16f',
      'openexr-32f',
      'png-sequence-16',
      'dnxhr-hq',
      'dnxhr-hqx',
      'dnxhr-444',
      'av1-delivery',
    ])

    for (const preset of DELIVERY_PRESETS) {
      expect(isDeliveryPresetId(preset.id)).toBe(true)
      expect(getDeliveryPreset(preset.id)).toEqual(preset)
      expect(resolveDeliveryOutputExtension(preset.nativeCodec)).toBe(preset.outputExtension)
      expect(resolveDeliveryAudioCodec(preset.nativeCodec)).toBe(preset.defaultAudioCodec)
    }
  })

  it('drops the export dialog delivery codec after an incompatible manual change', () => {
    expect(matchingDeliveryPreset('openexr-32f', 'prores', 'mov')?.nativeCodec).toBe('exr_32f')
    expect(matchingDeliveryPreset('openexr-32f', 'prores', 'mp4')).toBeNull()
    expect(matchingDeliveryPreset('av1-delivery', 'h265', 'mp4')).toBeNull()
  })

  it('distinguishes alpha-capable codecs and image sequences accurately', () => {
    expect(codecSupportsAlpha('prores_4444')).toBe(true)
    expect(codecSupportsAlpha('webm_vp9_alpha')).toBe(true)
    expect(codecSupportsAlpha('exr_16f')).toBe(true)
    expect(codecSupportsAlpha('exr_32f')).toBe(true)
    expect(codecSupportsAlpha('png_8')).toBe(true)
    expect(codecSupportsAlpha('png_16')).toBe(true)
    expect(codecSupportsAlpha('dnxhr_hqx')).toBe(false)
    expect(codecSupportsAlpha('av1')).toBe(false)
    expect(codecSupportsAlpha('h264')).toBe(false)

    expect(isImageSequenceCodec('exr_16f')).toBe(true)
    expect(isImageSequenceCodec('exr_32f')).toBe(true)
    expect(isImageSequenceCodec('png_8')).toBe(true)
    expect(isImageSequenceCodec('png_16')).toBe(true)
    expect(isImageSequenceCodec('prores_4444')).toBe(false)
  })
})
