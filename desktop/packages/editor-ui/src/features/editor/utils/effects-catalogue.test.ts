import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { getGpuCategoriesWithEffects } from '@/infrastructure/gpu-effects'
import { EFFECT_PRESETS } from '@/types/effects'
import { filterEffectsCatalogue } from './effects-catalogue'

const gpuCategories = getGpuCategoriesWithEffects()

function matches(query: string, t: ReturnType<typeof localeTranslator>) {
  const result = filterEffectsCatalogue({ query, t, presets: EFFECT_PRESETS, gpuCategories })
  return [
    ...result.quickActions,
    ...result.presets.map((p) => p.id),
    ...result.gpuCategories.flatMap((group) => group.effects.map((effect) => effect.id)),
  ]
}

describe('effects search', () => {
  it.each(SUPPORTED_LANGUAGE_CODES)('finds the hints, labels and English names in %s', (lang) => {
    const t = localeTranslator(lang)
    const find = (query: string) => matches(query, t)
    const hints = t('editor.mediaSidebar.effectsSearchPlaceholder').split('(')[1]!.split('...')[0]!.split(', ')
    expect(find(hints[0]!)).toContain('twixtor-optical-flow')
    expect(find(hints[1]!)).toContain('rsmb-motion-blur')
    expect(find(hints[2]!)).toContain('gpu-gaussian-blur')
    expect(find(t('editor.mediaSidebar.twixtorQuickApply'))).toContain('twixtor-optical-flow')
    expect(find(t('editor.mediaSidebar.rsmbQuickApply'))).toContain('rsmb-motion-blur')
    expect(find(t('editor.mediaSidebar.blankAdjustmentLayer'))).toContain('adjustment-layer')
    for (const { category, effects } of gpuCategories) {
      const categoryMatches = find(t(`effects.categories.${category}`))
      for (const { id, name } of effects) {
        expect(categoryMatches).toContain(id)
        expect(find(name), name).toContain(id)
        expect(find(t(`effects.names.${id}`, { defaultValue: name })), id).toContain(id)
      }
    }
    for (const { id, name } of EFFECT_PRESETS) {
      expect(find(name)).toContain(id)
      expect(find(t(`effects.builtInPresets.${id}`))).toContain(id)
    }
  })

  it.each([
    ['  FLUSSO   OTTICO ', 'twixtor-optical-flow'],
    ['rallentatore', 'twixtor-optical-flow'],
    ['mosso', 'rsmb-motion-blur'],
    ['sfocatura', 'gpu-gaussian-blur'],
    ['luminosità', 'gpu-brightness'],
    ['luminosita', 'gpu-brightness'],
    ['bilanciamento del bianco', 'gpu-temperature'],
    ['bianco e nero', 'gpu-grayscale'],
    ['temperatura', 'cold'],
    ['temperatura', 'warm'],
  ])('matches Italian "%s"', (query, expected) => {
    expect(matches(query, localeTranslator('it'))).toContain(expected)
  })

  it('distinguishes opposite looks when searching by temperature', () => {
    for (const [query, expected] of [['warm', 'warm'], ['cool', 'cold'], ['Caldo', 'warm'], ['Freddo', 'cold']] as const) {
      expect(matches(query, localeTranslator('it')).filter(id => id === 'cold' || id === 'warm')).toEqual([expected])
    }
  })
})
