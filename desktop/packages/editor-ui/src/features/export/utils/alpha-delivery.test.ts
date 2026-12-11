import { describe, expect, it } from 'vitest'
import deExport from '@/i18n/locales/partials/de/export.json'
import enExport from '@/i18n/locales/partials/en/export.json'
import esExport from '@/i18n/locales/partials/es/export.json'
import frExport from '@/i18n/locales/partials/fr/export.json'
import itExport from '@/i18n/locales/partials/it/export.json'
import jaExport from '@/i18n/locales/partials/ja/export.json'
import koExport from '@/i18n/locales/partials/ko/export.json'
import ptBrExport from '@/i18n/locales/partials/pt-BR/export.json'
import trExport from '@/i18n/locales/partials/tr/export.json'
import zhExport from '@/i18n/locales/partials/zh/export.json'
import {
  DELIVERY_PRESETS,
  codecSupportsAlpha,
  getDeliveryPreset,
  isDeliveryPresetId,
  isImageSequenceCodec,
  resolveDeliveryAudioCodec,
  resolveDeliveryOutputExtension,
} from './alpha-delivery'

const ALL_EXPORT_LOCALES = {
  de: deExport,
  en: enExport,
  es: esExport,
  fr: frExport,
  it: itExport,
  ja: jaExport,
  ko: koExport,
  'pt-BR': ptBrExport,
  tr: trExport,
  zh: zhExport,
} as const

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

  it('includes all alpha delivery and preset translations across all 10 locales', () => {
    const requiredStringKeys = [
      'alphaMode',
      'alphaModeHint',
      'alphaModeNone',
      'alphaModeStraight',
      'alphaModePremultiplied',
      'presetProres4444Alpha',
      'presetWebmVp9Alpha',
      'presetOpenExr16f',
      'presetOpenExr32f',
      'presetPngSequence16',
      'presetDnxHrHq',
      'presetDnxHrHqx',
      'presetDnxHr444',
      'presetAv1',
    ] as const

    for (const [locale, bundle] of Object.entries(ALL_EXPORT_LOCALES)) {
      const settings = bundle.export.settings as Record<string, unknown>
      for (const key of requiredStringKeys) {
        expect(typeof settings[key], `${locale}: export.settings.${key}`).toBe('string')
        expect((settings[key] as string).trim().length, `${locale}: ${key} non-empty`).toBeGreaterThan(0)
      }
      const badge = settings.alphaBadge as Record<string, unknown> | undefined
      expect(typeof badge?.straight, `${locale}: alphaBadge.straight`).toBe('string')
      expect(typeof badge?.premultiplied, `${locale}: alphaBadge.premultiplied`).toBe('string')
    }
  })
})
