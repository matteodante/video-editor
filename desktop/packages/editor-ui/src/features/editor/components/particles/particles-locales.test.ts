import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  EMITTER_SHAPE_KINDS,
  PARTICLE_BLEND_MODES,
  PARTICLE_PRESET_IDS,
  SPRITE_KINDS,
} from './types'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/particles.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function particlesPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) =>
    path.endsWith(`/partials/${lang}/particles.json`),
  )?.[1].default
}

const KEYS = [
  'particles.title',
  'particles.maxCountBadge',
  'particles.presets.label',
  ...PARTICLE_PRESET_IDS.map((p) => `particles.presets.${p}`),
  'particles.emitter.shape',
  ...EMITTER_SHAPE_KINDS.map((s) => `particles.emitter.shapes.${s}`),
  'particles.emitter.boxSize',
  'particles.emitter.sphereRadius',
  'particles.emitter.layerWidth',
  'particles.emitter.layerHeight',
  'particles.emitter.originAxis',
  'particles.emitter.birthRate',
  'particles.emitter.lifetime',
  'particles.emitter.maxParticles',
  'particles.emitter.seed',
  'particles.emitter.randomizeSeed',
  'particles.emitter.initialSpeed',
  'particles.emitter.spreadDeg',
  'particles.physics.title',
  'particles.physics.gravityAxis',
  'particles.physics.drag',
  'particles.physics.turbulenceStrength',
  'particles.physics.turbulenceScale',
  'particles.physics.turbulenceSpeed',
  'particles.visual.title',
  ...SPRITE_KINDS.map((k) => `particles.visual.sprites.${k}`),
  ...PARTICLE_BLEND_MODES.map((m) => `particles.visual.blendModes.${m}`),
  'particles.visual.motionBlurStretch',
  'particles.visual.sizeOverLife',
  'particles.visual.colorOverLife',
  'particles.visual.addStop',
  'particles.visual.removeStop',
  'particles.overlay.label',
  'particles.overlay.originHandle',
  'particles.overlay.directionHandle',
  'particles.overlay.boundsHandle',
]

describe('3D GPU particle locales', () => {
  it('every supported language ships a particles.json matching the English key tree', () => {
    const english = keyPaths(particlesPartial('en'))
    expect(english.length).toBeGreaterThan(35)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(particlesPartial(lang), lang).toBeDefined()
      expect(keyPaths(particlesPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s translates every particle key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
