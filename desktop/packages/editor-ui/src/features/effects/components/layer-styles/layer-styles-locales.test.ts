import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { LAYER_STYLE_FIELDS, LAYER_STYLE_KINDS, LAYER_STYLE_POSITIONS } from '@/types/layer-style'

/** Every key the Layer Styles and Time Remap UI, and their dopesheet rows, ask for. */
const KEYS = [
  'layerStyles.title',
  'layerStyles.add',
  'layerStyles.empty',
  'layerStyles.toggle',
  'layerStyles.remove',
  ...LAYER_STYLE_KINDS.map((kind) => `layerStyles.kinds.${kind}`),
  ...new Set(Object.values(LAYER_STYLE_FIELDS).flatMap((fields) => fields.map((field) => field.labelKey))),
  ...LAYER_STYLE_POSITIONS.map((position) => `layerStyles.positions.${position}`),
  'keyframes.groups.layerStyles',
  'timeRemap.title',
  'timeRemap.remap',
  'timeRemap.time',
  'keyframes.groups.timeRemap',
]

describe('layer style and time remap locales', () => {
  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text for every key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
    for (const key of ['layerStyles.toggle', 'layerStyles.remove']) {
      expect(t(key, { name: '<style>' })).toContain('<style>')
    }
  })
})
