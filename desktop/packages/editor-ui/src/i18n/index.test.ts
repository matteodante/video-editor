import { afterEach, describe, expect, it } from 'vitest'
import { applyI18nOverrides, i18n, i18nReady, loadLanguageResources } from './index'
import { SUPPORTED_LANGUAGE_CODES } from './languages'

type LocaleTree = Record<string, unknown>

const baseRawLocales = import.meta.glob<string>('./locales/*.json', {
  eager: true,
  query: '?raw',
  import: 'default',
})
const partialRawLocales = import.meta.glob<string>('./locales/partials/*/*.json', {
  eager: true,
  query: '?raw',
  import: 'default',
})
const uiSourceFiles = import.meta.glob<string>(
  ['../**/*.ts', '../**/*.tsx', '!../**/*.test.*', '!../**/*.spec.*', '!../**/*.d.ts'],
  {
    eager: true,
    query: '?raw',
    import: 'default',
  },
)

function isPlainObject(value: unknown): value is LocaleTree {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function collectLeafKeys(tree: LocaleTree, prefix = ''): string[] {
  const keys: string[] = []
  for (const [k, v] of Object.entries(tree)) {
    const full = prefix ? `${prefix}.${k}` : k
    if (isPlainObject(v)) keys.push(...collectLeafKeys(v, full))
    else keys.push(full)
  }
  return keys
}

describe('i18n locale deduplication guard (ARCH2-05)', () => {
  it('has zero duplicate leaf keys across base and partial JSON files in every locale', () => {
    const collisions: string[] = []
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const seen = new Map<string, string>()
      const baseRel = `./locales/${lang}.json`
      const baseRaw = baseRawLocales[baseRel]
      expect(baseRaw).toBeDefined()
      const baseSlice = JSON.parse(baseRaw ?? '{}') as LocaleTree
      for (const key of collectLeafKeys(baseSlice)) {
        seen.set(key, baseRel)
      }
      const prefix = `./locales/partials/${lang}/`
      const partials = Object.entries(partialRawLocales)
        .filter(([p]) => p.startsWith(prefix))
        .sort(([a], [b]) => a.localeCompare(b))
      for (const [rel, rawText] of partials) {
        const raw = JSON.parse(rawText) as LocaleTree
        const normalized = rel.endsWith('/effects.json') && !isPlainObject(raw.effects) ? { effects: raw } : raw
        for (const key of collectLeafKeys(normalized)) {
          const prev = seen.get(key)
          if (prev !== undefined) {
            collisions.push(`[${lang}] ${key}: ${prev} vs ${rel}`)
          } else {
            seen.set(key, rel)
          }
        }
      }
    }
    expect(collisions).toEqual([])
  })

  it('keeps identical leaf key sets across all 10 locales', () => {
    const keysByLang = new Map<string, Set<string>>()
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const merged = new Set<string>()
      const baseSlice = JSON.parse(baseRawLocales[`./locales/${lang}.json`] ?? '{}') as LocaleTree
      for (const key of collectLeafKeys(baseSlice)) merged.add(key)
      const prefix = `./locales/partials/${lang}/`
      for (const [rel, rawText] of Object.entries(partialRawLocales)) {
        if (!rel.startsWith(prefix)) continue
        const raw = JSON.parse(rawText) as LocaleTree
        const normalized =
          rel.endsWith('/effects.json') && !isPlainObject(raw.effects) ? { effects: raw } : raw
        for (const key of collectLeafKeys(normalized)) merged.add(key)
      }
      keysByLang.set(lang, merged)
    }
    const enKeys = keysByLang.get('en') ?? new Set<string>()
    const mismatches: string[] = []
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      if (lang === 'en') continue
      const langKeys = keysByLang.get(lang) ?? new Set<string>()
      for (const key of enKeys) {
        if (!langKeys.has(key)) mismatches.push(`[${lang}] missing ${key}`)
      }
      for (const key of langKeys) {
        if (!enKeys.has(key)) mismatches.push(`[${lang}] extra ${key}`)
      }
    }
    expect(mismatches).toEqual([])
  })

  it('defines every static t() / i18n.t() key referenced in editor-ui inside en', () => {
    const enKeys = new Set<string>()
    const baseSlice = JSON.parse(baseRawLocales['./locales/en.json'] ?? '{}') as LocaleTree
    for (const key of collectLeafKeys(baseSlice)) enKeys.add(key)
    for (const [rel, rawText] of Object.entries(partialRawLocales)) {
      if (!rel.startsWith('./locales/partials/en/')) continue
      const raw = JSON.parse(rawText) as LocaleTree
      const normalized =
        rel.endsWith('/effects.json') && !isPlainObject(raw.effects) ? { effects: raw } : raw
      for (const key of collectLeafKeys(normalized)) enKeys.add(key)
    }

    const missing: string[] = []
    const staticKeyRe = /(?:\bi18n\.t|\bt)\(\s*(['"])([A-Za-z0-9_.-]+)\1/g
    for (const [rel, source] of Object.entries(uiSourceFiles)) {
      staticKeyRe.lastIndex = 0
      let match: RegExpExecArray | null
      while ((match = staticKeyRe.exec(source)) !== null) {
        const key = match[2]!
        if (!key.includes('.')) continue
        if (!enKeys.has(key) && !enKeys.has(`${key}_one`) && !enKeys.has(`${key}_other`)) {
          missing.push(`${rel}: ${key}`)
        }
      }
    }
    expect(missing).toEqual([])
  })
})

describe('i18n overrides', () => {
  afterEach(() => {
    applyI18nOverrides(undefined)
  })

  it('overrides nested keys on eager en without clobbering sibling keys, and restores base text on reset', async () => {
    await i18nReady
    const originalTitle = i18n.getResource('en', 'translation', 'editor.shadowSection.title') as string
    const originalIntro = i18n.getResource('en', 'translation', 'editor.shadowSection.intro') as string
    const originalReason = i18n.getResource(
      'en',
      'translation',
      'export.settings.smartCopyStatus.shadow-pieces',
    ) as string

    applyI18nOverrides({
      en: {
        editor: {
          shadowSection: {
            title: 'Custom Brand Shadow',
          },
        },
        export: {
          settings: {
            smartCopyStatus: {
              'shadow-pieces': 'Custom Copy Reason',
            },
          },
        },
      },
    })
    expect(i18n.getResource('en', 'translation', 'editor.shadowSection.title')).toBe('Custom Brand Shadow')
    expect(i18n.getResource('en', 'translation', 'editor.shadowSection.intro')).toBe(originalIntro)
    expect(i18n.getResource('en', 'translation', 'export.settings.smartCopyStatus.shadow-pieces')).toBe(
      'Custom Copy Reason',
    )

    applyI18nOverrides({
      en: {
        export: {
          settings: {
            smartCopyStatus: {
              'shadow-pieces': 'Updated Copy Reason',
            },
          },
        },
      },
    })
    expect(i18n.getResource('en', 'translation', 'editor.shadowSection.title')).toBe(originalTitle)
    expect(i18n.getResource('en', 'translation', 'export.settings.smartCopyStatus.shadow-pieces')).toBe(
      'Updated Copy Reason',
    )

    applyI18nOverrides(undefined)
    expect(i18n.getResource('en', 'translation', 'export.settings.smartCopyStatus.shadow-pieces')).toBe(
      originalReason,
    )
  })

  it('applies, replaces, and restores overrides on lazily loaded locales', async () => {
    await i18nReady
    applyI18nOverrides({
      it: {
        editor: {
          shadowSection: {
            title: 'Ombra Personalizzata',
          },
        },
      },
    })
    await loadLanguageResources('it')
    expect(i18n.getResource('it', 'translation', 'editor.shadowSection.title')).toBe('Ombra Personalizzata')
    expect(i18n.getResource('it', 'translation', 'editor.shadowSection.intro')).toBeTruthy()

    applyI18nOverrides({
      it: {
        editor: {
          shadowSection: {
            title: 'Ombra Aggiornata',
          },
        },
      },
    })
    expect(i18n.getResource('it', 'translation', 'editor.shadowSection.title')).toBe('Ombra Aggiornata')

    applyI18nOverrides(undefined)
    const restoredTitle = i18n.getResource('it', 'translation', 'editor.shadowSection.title') as string
    expect(restoredTitle).toBeTruthy()
    expect(restoredTitle).not.toBe('Ombra Aggiornata')
  })

  it('defines media.picker.descFiltered and noFilesFiltered for video, audio, and image across all locales', async () => {
    await i18nReady
    const langs = ['de', 'en', 'es', 'fr', 'it', 'ja', 'ko', 'pt-BR', 'tr', 'zh'] as const
    for (const lang of langs) {
      await loadLanguageResources(lang)
      for (const kind of ['video', 'audio', 'image'] as const) {
        const desc = i18n.getResource(lang, 'translation', `media.picker.descFiltered.${kind}`)
        const empty = i18n.getResource(lang, 'translation', `media.picker.noFilesFiltered.${kind}`)
        expect(typeof desc, `${lang}: media.picker.descFiltered.${kind}`).toBe('string')
        expect(String(desc).trim().length, `${lang}: media.picker.descFiltered.${kind}`).toBeGreaterThan(0)
        expect(typeof empty, `${lang}: media.picker.noFilesFiltered.${kind}`).toBe('string')
        expect(String(empty).trim().length, `${lang}: media.picker.noFilesFiltered.${kind}`).toBeGreaterThan(0)
      }
    }
  })
})
