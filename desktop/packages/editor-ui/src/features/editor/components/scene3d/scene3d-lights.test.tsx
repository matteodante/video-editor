import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import {
  ExtrusionInspector,
  GltfMaterialPanel,
  LayerMaterialInspector,
  LightInspector,
  Scene3DEnvironmentPanel,
  createDefaultExtrusion,
  createDefaultFog3D,
  createDefaultGltfModel,
  createDefaultLayerMaterial3D,
  createDefaultLight3D,
  createDefaultMotionBlur3D,
  createDefaultSky3D,
  hexToRgbUnit,
  hydrateScene3DEnvironment,
  normalizeExtrusion,
  normalizeGltfModel,
  normalizeLayerMaterial3D,
  normalizeLight3D,
  rgbUnitToHex,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

describe('scene3d lights, extrusion, and glTF UI', () => {
  it('normalizes light, extrusion, glTF, and hex color helpers safely', () => {
    expect(rgbUnitToHex([1, 0.5, 0])).toBe('#ff8000')
    const [r, g, b] = hexToRgbUnit('#336699')
    expect(r).toBeCloseTo(0.2, 2)
    expect(g).toBeCloseTo(0.4, 2)
    expect(b).toBeCloseTo(0.6, 2)

    const clampedLight = normalizeLight3D({
      ...createDefaultLight3D('l1', 'spot'),
      intensity: -5,
      coneAngleDeg: 360,
      coneFeather: 2.5,
      shadowDarkness: 4,
      shadowDiffusion: 99,
      shadowBias: 0.5,
    })
    expect(clampedLight.intensity).toBe(0)
    expect(clampedLight.coneAngleDeg).toBe(178)
    expect(clampedLight.coneFeather).toBe(1)
    expect(clampedLight.shadowDarkness).toBe(1)
    expect(clampedLight.shadowDiffusion).toBe(16)
    expect(clampedLight.shadowBias).toBe(0.1)

    const clampedExt = normalizeExtrusion({
      ...createDefaultExtrusion(),
      depth: -10,
      bevelSegments: 99,
      frontMaterial: {
        ...createDefaultExtrusion().frontMaterial,
        metallic: 2,
        roughness: 0,
      },
    })
    expect(clampedExt.depth).toBe(0)
    expect(clampedExt.bevelSegments).toBe(16)
    expect(clampedExt.frontMaterial.metallic).toBe(1)
    expect(clampedExt.frontMaterial.roughness).toBe(0.04)

    const clampedGltf = normalizeGltfModel({
      ...createDefaultGltfModel('m-1'),
      scale: -2,
      iblIntensity: 20,
      metallicOverride: 1.8,
      roughnessOverride: 0.0,
    })
    expect(clampedGltf.scale).toBe(0.001)
    expect(clampedGltf.iblIntensity).toBe(8)
    expect(clampedGltf.metallicOverride).toBe(1)
    expect(clampedGltf.roughnessOverride).toBe(0.04)
  })

  it('renders LightInspector with Spot cone, falloff, and shadow controls', () => {
    const html = renderToStaticMarkup(
      <LightInspector
        light={createDefaultLight3D('spot-1', 'spot')}
        onChange={() => {}}
        onRemove={() => {}}
      />,
    )
    expect(html).toContain('data-testid="scene3d-light-inspector"')
    expect(html).toContain('data-testid="light-kind-select"')
    expect(html).toContain('data-testid="light-color-input"')
    expect(html).toContain('data-testid="light-cone-angle"')
    expect(html).toContain('data-testid="light-cone-feather"')
    expect(html).toContain('data-testid="light-casts-shadows"')
    expect(html).toContain('data-testid="light-shadow-darkness"')
    expect(html).toContain('data-testid="light-shadow-diffusion"')
    expect(html).toContain('data-testid="light-shadow-resolution"')
    expect(html).toContain('data-testid="light-shadow-light-size"')
    expect(html).toContain('data-testid="light-remove-button"')

    const ambientHtml = renderToStaticMarkup(
      <LightInspector light={createDefaultLight3D('amb-1', 'ambient')} onChange={() => {}} />,
    )
    expect(ambientHtml).not.toContain('data-testid="light-casts-shadows"')
    expect(ambientHtml).not.toContain('data-testid="light-cone-angle"')
  })

  it('renders ExtrusionInspector with bevel styles and Front/Bevel/Side PBR materials', () => {
    const ext = { ...createDefaultExtrusion(), bevelStyle: 'convex' as const }
    const html = renderToStaticMarkup(<ExtrusionInspector extrusion={ext} onChange={() => {}} />)
    expect(html).toContain('data-testid="scene3d-extrusion-inspector"')
    expect(html).toContain('data-testid="extrusion-depth-input"')
    expect(html).toContain('data-testid="extrusion-direction"')
    expect(html).toContain('data-testid="extrusion-bevel-style"')
    expect(html).toContain('data-testid="extrusion-bevel-depth"')
    expect(html).toContain('data-testid="extrusion-bevel-segments"')
    expect(html).toContain('data-testid="extrusion-front-section"')
    expect(html).toContain('data-testid="extrusion-bevel-section"')
    expect(html).toContain('data-testid="extrusion-side-section"')
  })

  it('renders GltfMaterialPanel with PBR metallic, roughness, IBL, shadow, and swatch controls', () => {
    const model = {
      ...createDefaultGltfModel('hero-glb'),
      metallicOverride: 0.75,
      roughnessOverride: 0.2,
    }
    const html = renderToStaticMarkup(<GltfMaterialPanel model={model} onChange={() => {}} />)
    expect(html).toContain('data-testid="scene3d-gltf-panel"')
    expect(html).toContain('data-testid="gltf-pbr-preview-swatch"')
    expect(html).toContain('data-testid="gltf-scale-input"')
    expect(html).toContain('data-testid="gltf-ibl-intensity"')
    expect(html).toContain('data-testid="gltf-metallic-input"')
    expect(html).toContain('data-testid="gltf-roughness-input"')
    expect(html).toContain('data-testid="gltf-casts-shadows"')
    expect(html).toContain('data-testid="gltf-receives-shadows"')
  })

  it('renders LayerMaterialInspector and clamps flat 3D layer material fields', () => {
    const clamped = normalizeLayerMaterial3D({
      ...createDefaultLayerMaterial3D(),
      shadowStrength: 2.5,
      metallic: -0.2,
      roughness: 0.0,
      reflection: 9.0,
    })
    expect(clamped.shadowStrength).toBe(1)
    expect(clamped.metallic).toBe(0)
    expect(clamped.roughness).toBe(0.04)
    expect(clamped.reflection).toBe(4)

    const html = renderToStaticMarkup(
      <LayerMaterialInspector material={createDefaultLayerMaterial3D()} onChange={() => {}} />,
    )
    expect(html).toContain('data-testid="scene3d-layer-material-inspector"')
    expect(html).toContain('data-testid="layer-material-accepts-lights"')
    expect(html).toContain('data-testid="layer-material-casts-shadows"')
    expect(html).toContain('data-testid="layer-material-receives-shadows"')
    expect(html).toContain('data-testid="layer-material-shadow-strength"')
    expect(html).toContain('data-testid="layer-material-metallic"')
    expect(html).toContain('data-testid="layer-material-roughness"')
    expect(html).toContain('data-testid="layer-material-reflection"')
  })

  it('renders Scene3DEnvironmentPanel with linear shading, sky, and fog controls', () => {
    const env = hydrateScene3DEnvironment({
      linearShading: true,
      sky: { ...createDefaultSky3D(), kind: 'gradient' },
      fog: { ...createDefaultFog3D(), mode: 'exponential', start: 400, end: 2200 },
      motionBlur: { ...createDefaultMotionBlur3D(), samples: 24, previewSamples: 6 },
    })
    expect(env.linearShading).toBe(true)
    expect(env.sky?.kind).toBe('gradient')
    expect(env.fog?.mode).toBe('exponential')
    expect(env.motionBlur?.samples).toBe(24)
    expect(env.motionBlur?.previewSamples).toBe(6)

    const html = renderToStaticMarkup(
      <Scene3DEnvironmentPanel environment={env} onChange={() => {}} />,
    )
    expect(html).toContain('data-testid="scene3d-environment-panel"')
    expect(html).toContain('data-testid="scene3d-linear-shading-toggle"')
    expect(html).toContain('data-testid="scene3d-sky-toggle"')
    expect(html).toContain('data-testid="scene3d-sky-kind"')
    expect(html).toContain('data-testid="scene3d-sky-top-color"')
    expect(html).toContain('data-testid="scene3d-sky-bottom-color"')
    expect(html).toContain('data-testid="scene3d-fog-toggle"')
    expect(html).toContain('data-testid="scene3d-fog-mode"')
    expect(html).toContain('data-testid="scene3d-fog-start"')
    expect(html).toContain('data-testid="scene3d-fog-end"')
    expect(html).toContain('data-testid="scene3d-motion-blur-toggle"')
    expect(html).toContain('data-testid="scene3d-mb-shutter-degrees"')
    expect(html).toContain('data-testid="scene3d-mb-shutter-phase"')
    expect(html).toContain('data-testid="scene3d-mb-samples"')
    expect(html).toContain('data-testid="scene3d-mb-preview-samples"')
    expect(html).toContain('data-testid="scene3d-mb-accumulate-dof"')
  })
})
