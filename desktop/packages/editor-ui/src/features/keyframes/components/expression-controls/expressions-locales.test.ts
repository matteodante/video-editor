import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { EXPRESSION_CONTROL_KINDS } from '@/types/keyframe'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/expressions.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function expressionsPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) => path.endsWith(`/partials/${lang}/expressions.json`))?.[1]
    .default
}

describe('expression editor and Expression Control locales', () => {
  it('every language has an expressions.json with the English key tree', () => {
    const english = keyPaths(expressionsPartial('en'))
    expect(english).toEqual(
      expect.arrayContaining(EXPRESSION_CONTROL_KINDS.map((kind) => `expressions.controls.kinds.${kind}`)),
    )
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(expressionsPartial(lang), lang).toBeDefined()
      expect(keyPaths(expressionsPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text for every key', (lang) => {
    const t = localeTranslator(lang)
    const missing = keyPaths(expressionsPartial('en')).filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })

  it.each(SUPPORTED_LANGUAGE_CODES.filter((lang) => lang !== 'en'))(
    '%s translates the Expression Control kinds',
    (lang) => {
      const english = localeTranslator('en')
      const t = localeTranslator(lang)
      for (const kind of EXPRESSION_CONTROL_KINDS) {
        const key = `expressions.controls.kinds.${kind}`
        expect(t(key, { defaultValue: '' }), `${lang} ${key}`).not.toBe(english(key, { defaultValue: '' }))
      }
    },
  )
})
