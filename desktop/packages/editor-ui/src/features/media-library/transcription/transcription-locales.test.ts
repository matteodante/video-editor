import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/transcription.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function transcriptionPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) =>
    path.endsWith(`/partials/${lang}/transcription.json`),
  )?.[1].default
}

function placeholders(text: string): string[] {
  return [...text.matchAll(/\{\{(\w+)\}\}/g)].map((match) => match[1]!).sort()
}

describe('transcription locales', () => {
  it('every language has a transcription.json with the English key tree', () => {
    const english = keyPaths(transcriptionPartial('en'))
    expect(english.length).toBeGreaterThan(0)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(transcriptionPartial(lang), lang).toBeDefined()
      expect(keyPaths(transcriptionPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text, with the same placeholders, for every key', (lang) => {
    const keys = keyPaths(transcriptionPartial('en'))
    const english = localeTranslator('en')
    const t = localeTranslator(lang)
    for (const key of keys) {
      const raw = String(t(key, { defaultValue: '', skipInterpolation: true }))
      expect(raw.trim(), `${lang} ${key}`).not.toBe('')
      expect(placeholders(raw), `${lang} ${key}`).toEqual(
        placeholders(String(english(key, { skipInterpolation: true }))),
      )
    }
  })
})
