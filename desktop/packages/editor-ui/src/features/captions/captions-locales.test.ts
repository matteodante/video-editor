import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/captions.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function captionsPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) => path.endsWith(`/partials/${lang}/captions.json`))?.[1]
    .default
}

function leaf(tree: unknown, path: string): unknown {
  return path.split('.').reduce<unknown>((node, part) => (node as Record<string, unknown> | undefined)?.[part], tree)
}

function placeholders(text: string): string[] {
  return [...text.matchAll(/\{\{(\w+)\}\}/g)].map((match) => match[1]!).sort()
}

describe('caption file locales', () => {
  it('every language has a captions.json with the English key tree', () => {
    const english = keyPaths(captionsPartial('en'))
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(captionsPartial(lang), lang).toBeDefined()
      expect(keyPaths(captionsPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has text for every key with the English placeholders', (lang) => {
    const english = captionsPartial('en')
    const own = captionsPartial(lang)
    for (const path of keyPaths(english)) {
      const text = leaf(own, path)
      expect(typeof text === 'string' && text.trim() !== '', `${lang} ${path}`).toBe(true)
      expect(placeholders(text as string), `${lang} ${path}`).toEqual(placeholders(leaf(english, path) as string))
    }
    const t = localeTranslator(lang)
    expect(t('captions.cueCount', { count: 7 })).toContain('7')
    expect(t('toolbar.importCaptions', { defaultValue: '' })).not.toBe('')
  })
})
