import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTree } from '@/i18n/test-locale-trees'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/transcript-editing.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function partial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) =>
    path.endsWith(`/partials/${lang}/transcript-editing.json`),
  )?.[1].default
}

/** Every key the engine cut path, its refusals and the transcript pause control ask for. */
const KEYS = [
  'textCut.engineMissing',
  'textCut.failed',
  'textCut.refusal.syncLockedTracks',
  'textCut.refusal.keyframes',
  'textCut.refusal.transitions',
  'textCut.refusal.linkedClips',
  'textCut.refusal.unmappedClips',
  'transcriptPauses.label',
  'transcriptPauses.unit',
  'transcriptPauses.preview',
  'transcriptPauses.none',
  'transcriptPauses.computing',
  'transcriptPauses.apply',
  'transcriptPauses.needsTranscript',
  'transcriptPauses.invalid',
  'transcriptPauses.failed',
  'transcriptPauses.toastRemoved',
]

describe('transcript editing locales', () => {
  it('every language has a transcript-editing.json with the English key tree', () => {
    const english = keyPaths(partial('en'))
    expect(english).toEqual([...KEYS].sort())
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(keyPaths(partial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text for every key with the English placeholders', (lang) => {
    const text = (tree: Record<string, unknown>, key: string): unknown =>
      key.split('.').reduce<unknown>((node, part) => (node as Record<string, unknown> | undefined)?.[part], tree)
    const placeholders = (value: unknown) => (String(value).match(/\{\{\w+\}\}/g) ?? []).sort()
    const tree = localeTree(lang)
    const english = localeTree('en')
    for (const key of [...KEYS, 'transcript.toastRemoved']) {
      const value = text(tree, key)
      expect(typeof value === 'string' && value.trim() !== '', `${lang} ${key}`).toBe(true)
      expect(placeholders(value), `${lang} ${key}`).toEqual(placeholders(text(english, key)))
    }
  })
})
