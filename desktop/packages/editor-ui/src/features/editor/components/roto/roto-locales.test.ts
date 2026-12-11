import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { INPAINT_QUALITIES, KEYER_VIEW_MODES, ROTO_TOOL_MODES } from './types'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/roto.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function rotoPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) => path.endsWith(`/partials/${lang}/roto.json`))?.[1]
    .default
}

const KEYS = [
  'roto.title',
  'roto.promptCount',
  'roto.brushSize',
  'roto.tools.label',
  ...ROTO_TOOL_MODES.map((mode) => `roto.tools.${mode}`),
  'roto.refine.feather',
  'roto.refine.choke',
  'roto.refine.invert',
  'roto.actions.segmentFrame',
  'roto.actions.propagate',
  'roto.actions.cancel',
  'roto.actions.cancelProgress',
  'roto.actions.clear',
  'roto.actions.reset',
  'roto.model.downloadTitle',
  'roto.model.downloadDescription',
  'roto.model.downloadAction',
  'roto.model.downloading',
  'roto.inpaint.title',
  'roto.inpaint.qualityLabel',
  ...INPAINT_QUALITIES.map((q) => `roto.inpaint.qualities.${q}`),
  'roto.inpaint.removeObject',
  'roto.inpaint.cancelling',
  'roto.keyer.chromaTitle',
  'roto.keyer.lumaTitle',
  'roto.keyer.viewModeLabel',
  ...KEYER_VIEW_MODES.map((mode) => `roto.keyer.views.${mode}`),
  'roto.keyer.screenSoftness',
  'roto.keyer.clipBlack',
  'roto.keyer.clipWhite',
  'roto.keyer.edgeChoke',
  'roto.keyer.spillSuppression',
  'roto.keyer.thresholdLow',
  'roto.keyer.thresholdHigh',
  'roto.keyer.softness',
  'roto.keyer.invertMatte',
]

describe('roto and keyer locales', () => {
  it('every supported language ships a roto.json matching the English key tree', () => {
    const english = keyPaths(rotoPartial('en'))
    expect(english.length).toBeGreaterThan(25)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(rotoPartial(lang), lang).toBeDefined()
      expect(keyPaths(rotoPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s translates every roto and keyer key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
