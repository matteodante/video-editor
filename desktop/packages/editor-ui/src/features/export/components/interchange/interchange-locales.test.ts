import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/interchange.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function interchangePartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) =>
    path.endsWith(`/partials/${lang}/interchange.json`),
  )?.[1].default
}

function leaf(tree: unknown, path: string): unknown {
  return path
    .split('.')
    .reduce<unknown>(
      (node, part) => (node as Record<string, unknown> | undefined)?.[part],
      tree,
    )
}

function placeholders(text: string): string[] {
  return [...text.matchAll(/\{\{(\w+)\}\}/g)].map((match) => match[1]!).sort()
}

describe('timeline interchange locales', () => {
  it('every language has an interchange.json matching the English key tree', () => {
    const english = keyPaths(interchangePartial('en'))
    expect(english.length).toBeGreaterThan(0)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(interchangePartial(lang), lang).toBeDefined()
      expect(keyPaths(interchangePartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)(
    '%s has non-empty strings and matching placeholders for every interchange key',
    (lang) => {
      const english = interchangePartial('en')
      const own = interchangePartial(lang)
      for (const path of keyPaths(english)) {
        const text = leaf(own, path)
        expect(typeof text === 'string' && text.trim() !== '', `${lang} ${path}`).toBe(true)
        expect(placeholders(text as string), `${lang} ${path}`).toEqual(
          placeholders(leaf(english, path) as string),
        )
      }
      const t = localeTranslator(lang)
      expect(t('interchange.warnings.heading', { count: 3 })).toContain('3')
      expect(t('interchange.formats.otio.label', { defaultValue: '' })).not.toBe('')
      expect(t('interchange.formats.aaf.label', { defaultValue: '' })).not.toBe('')
    },
  )
})
