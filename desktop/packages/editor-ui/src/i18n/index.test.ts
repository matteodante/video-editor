import { afterEach, describe, expect, it } from 'vitest'
import { applyI18nOverrides, i18n, i18nReady, loadLanguageResources } from './index'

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
