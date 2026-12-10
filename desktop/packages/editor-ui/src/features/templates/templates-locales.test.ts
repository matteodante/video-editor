import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { PROMOTABLE_EXPRESSION_CONTROL_KINDS } from '@/types/composition-controls'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/templates.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function templatesPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) => path.endsWith(`/partials/${lang}/templates.json`))?.[1]
    .default
}

/** Every key the template browser and the template control sections ask for. */
const KEYS = [
  'templates.tabLabel',
  'templates.projectSection',
  'templates.packagesSection',
  'templates.projectEmpty',
  'templates.packagesEmpty',
  'templates.controlCount',
  'templates.addToTimeline',
  'templates.saveAsPackage',
  'templates.import',
  'templates.refresh',
  'templates.added',
  'templates.saved',
  'templates.imported',
  'templates.errors.commandFailed',
  'templates.errors.addFailed',
  'templates.errors.saveFailed',
  'templates.errors.importFailed',
  'templates.errors.listFailed',
  'templates.controls.authoringTitle',
  'templates.controls.authoringHint',
  'templates.controls.add',
  'templates.controls.addAnother',
  'templates.controls.allExposed',
  'templates.controls.noCandidates',
  'templates.controls.rename',
  'templates.controls.remove',
  'templates.controls.instanceTitle',
  'templates.controls.instanceHint',
  'templates.controls.overridden',
  'templates.controls.reset',
  'templates.controls.properties.text',
  'templates.controls.properties.textColor',
  'templates.controls.properties.fillColor',
  'templates.controls.properties.strokeColor',
  ...PROMOTABLE_EXPRESSION_CONTROL_KINDS.map((kind) => `templates.controls.kinds.${kind}`),
  'templates.controls.axes.x',
  'templates.controls.axes.y',
  'templates.controls.axes.z',
]

describe('template locales', () => {
  it('every language has a templates.json with the English key tree', () => {
    const english = keyPaths(templatesPartial('en'))
    expect(english).toEqual([...KEYS].sort())
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(templatesPartial(lang), lang).toBeDefined()
      expect(keyPaths(templatesPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text for every key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
