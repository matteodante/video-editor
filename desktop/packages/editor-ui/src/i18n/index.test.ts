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
})
