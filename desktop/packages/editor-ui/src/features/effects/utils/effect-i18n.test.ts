import { describe, expect, it } from 'vitest'
import i18next, { type TFunction } from 'i18next'
import { getGpuEffect } from '@/infrastructure/gpu-effects'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { getEffectDefinitionName, getEffectOptionLabel, getEffectParamLabel } from './effect-i18n'

type Tree = Record<string, unknown>

const baseLocales = import.meta.glob<{ default: Tree }>('../../../i18n/locales/*.json', { eager: true })
const partialLocales = import.meta.glob<{ default: Tree }>('../../../i18n/locales/partials/*/*.json', {
  eager: true,
})

function deepMerge(target: Tree, source: Tree): void {
  for (const [key, value] of Object.entries(source)) {
    const existing = target[key]
    if (isTree(existing) && isTree(value)) deepMerge(existing, value)
    else target[key] = value
  }
}

function isTree(value: unknown): value is Tree {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** The same merge `i18n/index.ts` runs: base file, then partials in path order. */
function localeTree(lang: string): Tree {
  const tree: Tree = structuredClone(baseLocales[`../../../i18n/locales/${lang}.json`]?.default ?? {})
  const prefix = `../../../i18n/locales/partials/${lang}/`
  for (const [path, mod] of Object.entries(partialLocales)
    .filter(([path]) => path.startsWith(prefix))
    .sort(([a], [b]) => a.localeCompare(b))) {
    const slice = mod.default
    deepMerge(tree, path.endsWith('/effects.json') && !isTree(slice.effects) ? { effects: slice } : slice)
  }
  return tree
}

function translator(lang: string): TFunction {
  const instance = i18next.createInstance()
  void instance.init({
    lng: lang,
    fallbackLng: false,
    initAsync: false,
    resources: { [lang]: { translation: localeTree(lang) } },
    interpolation: { escapeValue: false },
  })
  return instance.t
}

const CROSS_LAYER_EFFECTS = [
  'gpu-displacement-map',
  'gpu-set-matte',
  'gpu-compound-blur',
  'gpu-calculations',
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
