import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { MASK_MODES, TRACK_MATTE_MODES } from '@/types/masks'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/masks.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function masksPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) => path.endsWith(`/partials/${lang}/masks.json`))?.[1]
    .default
}

/** Every key the mask and track matte controls, and their dopesheet row, ask for. */
const KEYS = [
  'masks.mode',
  ...MASK_MODES.map((mode) => `masks.modes.${mode}`),
  'masks.expansion',
  'masks.trackMatte.title',
  'masks.trackMatte.layer',
  'masks.trackMatte.none',
  'masks.trackMatte.mode',
  ...TRACK_MATTE_MODES.map((mode) => `masks.trackMatte.modes.${mode}`),
  ...TRACK_MATTE_MODES.map((mode) => `masks.trackMatte.hints.${mode}`),
  'keyframes.properties.maskExpansion',
  'keyframes.groups.mask',
  'editor.shapeSection.mixed',
  'editor.shapeSection.resetToDefault',
]

describe('mask and track matte locales', () => {
  it('every language has a masks.json with the English key tree', () => {
    const english = keyPaths(masksPartial('en'))
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(masksPartial(lang), lang).toBeDefined()
      expect(keyPaths(masksPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text for every key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
