import { describe, expect, it } from 'vitest'
import { HOTKEYS, type HotkeyKey } from '@/config/hotkeys'
import { i18n, i18nReady, loadLanguageResources } from '@/i18n'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { HOTKEY_EDITOR_SECTIONS } from './hotkey-editor-sections'

type JsonTree = Record<string, unknown>

const partialModules = import.meta.glob<{ default: JsonTree }>(
  '../../../i18n/locales/partials/*/*.json',
  { eager: true },
)

function collectLeafKeys(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null || Array.isArray(tree)) {
    return prefix ? [prefix] : []
  }
  const out: string[] = []
  for (const [k, v] of Object.entries(tree as JsonTree)) {
    const next = prefix ? `${prefix}.${k}` : k
    if (typeof v === 'object' && v !== null && !Array.isArray(v)) {
      out.push(...collectLeafKeys(v, next))
    } else {
      out.push(next)
    }
  }
  return out
}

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

  it('keeps all 10 locale partial JSON files in key parity with English', () => {
    const partialsByLang = new Map<string, Map<string, JsonTree>>()
    for (const [modPath, mod] of Object.entries(partialModules)) {
      const match = /\/partials\/([^/]+)\/([^/]+\.json)$/.exec(modPath)
      if (!match) continue
      const [, lang, file] = match
      if (!partialsByLang.has(lang!)) partialsByLang.set(lang!, new Map())
      partialsByLang.get(lang!)!.set(file!, mod.default)
    }

    const enFiles = partialsByLang.get('en')
    expect(enFiles).toBeDefined()

    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const langFiles = partialsByLang.get(lang)
      expect(langFiles, `Missing partial folder for "${lang}"`).toBeDefined()
      for (const [file, enTree] of enFiles!.entries()) {
        const langTree = langFiles!.get(file)
        expect(langTree, `Missing partial "${file}" for "${lang}"`).toBeDefined()
        const enLeafKeys = collectLeafKeys(enTree)
        const langLeafKeys = new Set(collectLeafKeys(langTree))
        const missing = enLeafKeys.filter((k) => !langLeafKeys.has(k))
        expect(missing, `Missing keys in ${lang}/${file}`).toEqual([])
      }
    }
  })
})
