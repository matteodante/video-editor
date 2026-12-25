import { describe, expect, it } from 'vitest'
import { getGpuEffect } from '@/infrastructure/gpu-effects'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator as translator } from '@/i18n/test-locale-trees'
import { getEffectDefinitionName, getEffectOptionLabel, getEffectParamLabel } from './effect-i18n'

const CROSS_LAYER_EFFECTS = [
  'gpu-displacement-map',
  'gpu-set-matte',
  'gpu-compound-blur',
  'gpu-calculations',
  'gpu-luma-key',
]

describe('cross-layer effect labels', () => {
  it.each(SUPPORTED_LANGUAGE_CODES)('%s translates every name, param, option and the None entry', (lang) => {
    const t = translator(lang)
    const missing: string[] = []
    const check = (key: string) => {
      const value = t(key, { defaultValue: '' })
      if (typeof value !== 'string' || value.trim() === '') missing.push(key)
    }
    check('effects.panel.noLayer')
    for (const id of CROSS_LAYER_EFFECTS) {
      const definition = getGpuEffect(id)!
      check(`effects.names.${id}`)
      for (const [key, param] of Object.entries(definition.params)) {
        check(`effects.paramsFor.${id}.${key}`)
        for (const option of param.options ?? []) check(`effects.optionsFor.${id}.${option.value}`)
      }
    }
    expect(missing).toEqual([])
  })

  it('reads the scoped labels before the shared ones', () => {
    const en = translator('en')
    const it_ = translator('it')
    const setMatte = getGpuEffect('gpu-set-matte')!
    const green = setMatte.params.channel!.options!.find((option) => option.value === 'green')!
    expect(getEffectOptionLabel(en, setMatte, 'channel', green)).toBe('Green')
    expect(getEffectParamLabel(en, setMatte, 'invert')).toBe('Invert Matte')
    expect(getEffectDefinitionName(it_, setMatte)).toBe('Imposta mascherino')
    expect(getEffectParamLabel(it_, getGpuEffect('gpu-calculations')!, 'mode')).toBe('Metodo di fusione')
  })

  it('keeps the shared labels for effects without scoped ones', () => {
    const en = translator('en')
    const chromaKey = getGpuEffect('gpu-chroma-key')!
    const green = chromaKey.params.keyColor!.options!.find((option) => option.value === 'green')!
    expect(getEffectOptionLabel(en, chromaKey, 'keyColor', green)).toBe('Green Screen')
    expect(getEffectDefinitionName(en, chromaKey)).toBe(chromaKey.name)
  })
})
