import { describe, expect, it } from 'vitest'
import { HOTKEYS, type HotkeyKey } from '@/config/hotkeys'
import { i18n, i18nReady, loadLanguageResources } from '@/i18n'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { HOTKEY_EDITOR_SECTIONS } from './hotkey-editor-sections'

describe('HOTKEY_EDITOR_SECTIONS & 10-locale completeness', () => {
  it('registers every key in HOTKEYS and resolves all section/item i18n keys across all 10 locales', async () => {
    const registeredKeys = new Set<HotkeyKey>(
      HOTKEY_EDITOR_SECTIONS.flatMap((section) => section.items.flatMap((item) => item.keys)),
    )
    const missingFromSections = (Object.keys(HOTKEYS) as HotkeyKey[]).filter(
      (key) => !registeredKeys.has(key),
    )
    expect(missingFromSections).toEqual([])

    const i18nKeys = HOTKEY_EDITOR_SECTIONS.flatMap((section) => [
      section.titleKey,
      section.blurbKey,
      ...section.items.map((item) => item.labelKey),
    ])

    await i18nReady
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      await loadLanguageResources(lang)
      for (const key of i18nKeys) {
        const value = i18n.getResource(lang, 'translation', key)
        expect(typeof value, `Expected non-empty translation for "${key}" in "${lang}"`).toBe('string')
        expect((value as string).length, `Empty translation for "${key}" in "${lang}"`).toBeGreaterThan(0)
      }
    }
  })
})
