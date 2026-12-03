import { afterEach, describe, expect, it } from 'vitest'
import { applyI18nOverrides, i18n, i18nReady, loadLanguageResources } from './index'

describe('i18n overrides', () => {
  afterEach(() => {
    applyI18nOverrides(undefined)
  })

  it('overrides nested keys on eager en without clobbering sibling keys', async () => {
    await i18nReady
    const originalTitle = i18n.getResource('en', 'translation', 'editor.shadowSection.title') as string
    const originalIntro = i18n.getResource('en', 'translation', 'editor.shadowSection.intro') as string
    try {
      applyI18nOverrides({
        en: {
          editor: {
            shadowSection: {
              title: 'Custom Brand Shadow',
            },
          },
        },
      })
      expect(i18n.getResource('en', 'translation', 'editor.shadowSection.title')).toBe('Custom Brand Shadow')
      expect(i18n.getResource('en', 'translation', 'editor.shadowSection.intro')).toBe(originalIntro)
    } finally {
      applyI18nOverrides({
        en: {
          editor: {
            shadowSection: {
              title: originalTitle,
            },
          },
        },
      })
    }
  })

  it('applies overrides when loading a lazy locale and when updating an already loaded locale', async () => {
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
  })
})
