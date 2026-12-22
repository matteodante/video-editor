import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  EXTRUSION_BEVEL_STYLES,
  EXTRUSION_DIRECTIONS,
  FOG3D_MODES,
  LIGHT3D_KINDS,
  LIGHT_FALLOFF_MODES,
  SHADOW_RESOLUTIONS,
  SKY3D_KINDS,
} from './types'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/scene3d-lights.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function scene3dLightsPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) =>
    path.endsWith(`/partials/${lang}/scene3d-lights.json`),
  )?.[1].default
}

const KEYS = [
  'scene3dLights.light.title',
  'scene3dLights.light.remove',
  'scene3dLights.light.type',
  ...LIGHT3D_KINDS.map((k) => `scene3dLights.light.kinds.${k}`),
  'scene3dLights.light.color',
  'scene3dLights.light.intensity',
  'scene3dLights.light.position',
  'scene3dLights.light.target',
  'scene3dLights.light.direction',
  'scene3dLights.light.coneAngle',
  'scene3dLights.light.coneFeather',
  'scene3dLights.light.falloff',
  ...LIGHT_FALLOFF_MODES.map((m) => `scene3dLights.light.falloffModes.${m}`),
  'scene3dLights.light.castsShadows',
  'scene3dLights.light.shadowDarkness',
  'scene3dLights.light.shadowDiffusion',
  'scene3dLights.light.shadowBias',
  'scene3dLights.light.shadowResolution',
  'scene3dLights.light.shadowLightSize',
  'scene3dLights.light.shadowFitCamera',
  'scene3dLights.extrusion.title',
  'scene3dLights.extrusion.enable',
  'scene3dLights.extrusion.depth',
  'scene3dLights.extrusion.direction',
  ...EXTRUSION_DIRECTIONS.map((d) => `scene3dLights.extrusion.directions.${d}`),
  'scene3dLights.extrusion.bevelStyle',
  ...EXTRUSION_BEVEL_STYLES.map((s) => `scene3dLights.extrusion.bevelStyles.${s}`),
  'scene3dLights.extrusion.bevelDepth',
  'scene3dLights.extrusion.bevelSegments',
  'scene3dLights.extrusion.frontMaterial',
  'scene3dLights.extrusion.bevelMaterial',
  'scene3dLights.extrusion.sideMaterial',
  'scene3dLights.material.title',
  'scene3dLights.material.enable',
  'scene3dLights.material.baseColor',
  'scene3dLights.material.metallic',
  'scene3dLights.material.roughness',
  'scene3dLights.material.acceptsLights',
  'scene3dLights.material.castsShadows',
  'scene3dLights.material.receivesShadows',
  'scene3dLights.material.shadowStrength',
  'scene3dLights.material.reflection',
  'scene3dLights.gltf.title',
  'scene3dLights.gltf.pbrPreview',
  'scene3dLights.gltf.scale',
  'scene3dLights.gltf.iblIntensity',
  'scene3dLights.gltf.baseColorTint',
  'scene3dLights.gltf.castsShadows',
  'scene3dLights.gltf.receivesShadows',
  'scene3dLights.scene.linearShading',
  'scene3dLights.scene.skyTitle',
  'scene3dLights.scene.skyKind',
  ...SKY3D_KINDS.map((k) => `scene3dLights.scene.skyKinds.${k}`),
  'scene3dLights.scene.skyColor',
  'scene3dLights.scene.skyTopColor',
  'scene3dLights.scene.skyBottomColor',
  'scene3dLights.scene.skyImage',
  'scene3dLights.scene.skyImageSelect',
  'scene3dLights.scene.skyImageEmpty',
  'scene3dLights.scene.skyImageClear',
  'scene3dLights.scene.skyRotation',
  'scene3dLights.scene.skyIntensity',
  'scene3dLights.scene.fogTitle',
  'scene3dLights.scene.fogMode',
  ...FOG3D_MODES.map((m) => `scene3dLights.scene.fogModes.${m}`),
  'scene3dLights.scene.fogColor',
  'scene3dLights.scene.fogStart',
  'scene3dLights.scene.fogEnd',
  'scene3dLights.scene.motionBlurTitle',
  'scene3dLights.scene.shutterDegrees',
  'scene3dLights.scene.shutterPhase',
  'scene3dLights.scene.exportSamples',
  'scene3dLights.scene.previewSamples',
  'scene3dLights.scene.accumulateDof',
]

describe('scene3d-lights 10-locale completeness', () => {
  it('every supported language ships a scene3d-lights.json matching the English key tree', () => {
    const english = keyPaths(scene3dLightsPartial('en'))
    expect(english.length).toBeGreaterThanOrEqual(KEYS.length)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(scene3dLightsPartial(lang), lang).toBeDefined()
      expect(keyPaths(scene3dLightsPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s translates every scene3dLights key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
