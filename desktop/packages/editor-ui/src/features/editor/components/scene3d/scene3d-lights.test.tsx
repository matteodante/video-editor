import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import { Scene3DSection } from '../properties-sidebar/clip-panel/scene3d-section'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import type { TimelineItem } from '@/types/timeline'
import {
  ExtrusionInspector,
  GltfMaterialPanel,
  LayerMaterialInspector,
  LightInspector,
  SHADOW_RESOLUTIONS,
  Scene3DEnvironmentPanel,
  applySkyKindSelection,
  clearSkyImageState,
  collectProjectSkyImages,
  createDefaultExtrusion,
  createDefaultFog3D,
  createDefaultGltfModel,
  createDefaultLayerMaterial3D,
  createDefaultLight3D,
  createDefaultMotionBlur3D,
  createDefaultSky3D,
  hydrateScene3DEnvironment,
  normalizeExtrusion,
  normalizeGltfModel,
  normalizeLayerMaterial3D,
  normalizeLight3D,
  supportsLayerMaterial3D,
} from './index'
import { LightFields } from './light-controls'
import { lightAtPlayhead, lightEditCommand } from './light-edit'
import { lightDiffPatch, sceneEnvironmentCommand } from './scene-controls'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

describe('scene3d lights, extrusion, and glTF UI', () => {
  it('normalizes light, extrusion and glTF safely', () => {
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
    expect(clampedGltf.scale).toBe(0.0001)
    expect(clampedGltf.iblIntensity).toBe(20)
    expect(normalizeGltfModel({ ...clampedGltf, scale: 1e6, iblIntensity: 101 }))
      .toMatchObject({ scale: 1e5, iblIntensity: 100 })
    expect(normalizeLight3D({ ...clampedLight, radius: 1e8, falloffDistance: 1 }))
      .toMatchObject({ radius: 1e7, falloffDistance: 1 })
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
    const html = renderToStaticMarkup(<ExtrusionInspector scope="test" extrusion={ext} onChange={() => {}} />)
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
    const html = renderToStaticMarkup(<GltfMaterialPanel scope="test" model={model} onChange={() => {}} />)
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
      <LayerMaterialInspector scope="test" material={createDefaultLayerMaterial3D()} onChange={() => {}} />,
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

  it.each([-1, 1])('bounds sky rotation (%i)', (sign) => {
    const value = hydrateScene3DEnvironment({
      sky: { kind: 'image', mediaId: 'pano', rotationDeg: sign * 360_001 },
    })
    expect(value.sky?.rotationDeg).toBe(sign * 360_000)
    expect(sceneEnvironmentCommand(value, 'sequence')).toMatchObject({
      op: 'setScene3dSettings',
      composition_id: 'sequence',
      patch: { sky: { rotationDeg: sign * 360_000 } },
    })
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
      <Scene3DEnvironmentPanel scope="test" environment={env} onChange={() => {}} />,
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

  it('aligns UI light and extrusion limits with Rust bounds', () => {
    expect([...SHADOW_RESOLUTIONS]).toEqual([256, 512, 1024, 2048, 4096])

    const lightHtml = renderToStaticMarkup(
      <LightInspector light={createDefaultLight3D('spot-limits', 'spot')} onChange={() => {}} />,
    )
    expect(lightHtml).toContain('value="256"')
    expect(lightHtml).toMatch(/max="1000"[^>]*data-testid="light-shadow-light-size"|data-testid="light-shadow-light-size"[^>]*max="1000"/)
    expect(lightHtml).not.toMatch(/max="500"[^>]*data-testid="light-shadow-light-size"/)
    expect(lightHtml).not.toMatch(/max="20"[^>]*data-testid="light-intensity-input"/)

    const extHtml = renderToStaticMarkup(
      <ExtrusionInspector scope="test" extrusion={createDefaultExtrusion()} onChange={() => {}} />,
    )
    expect(extHtml).not.toMatch(/max="1000"[^>]*data-testid="extrusion-depth-input"/)
    expect(extHtml).not.toMatch(/max="200"[^>]*data-testid="extrusion-bevel-depth"/)
  })

  it('renders a clearable project image picker and rotation control for image sky', () => {
    const images = collectProjectSkyImages(
      [
        { id: 'img-sky', fileName: 'sunset.hdr', mimeType: 'image/vnd.radiance' },
        { id: 'vid-1', fileName: 'clip.mp4', mimeType: 'video/mp4' },
      ],
      { 'img-2': '/tmp/clouds.png', 'aud-1': '/tmp/bgm.wav' },
      null,
    )
    expect(images).toEqual([
      { id: 'img-sky', label: 'sunset.hdr' },
      { id: 'img-2', label: 'clouds.png' },
    ])

    // Switching to image sky without any images never produces an invalid Rust sky payload.
    const emptySwitch = applySkyKindSelection(createDefaultSky3D(), 'image', [])
    expect(emptySwitch.nextSky).toBeNull()
    expect(emptySwitch.awaitingImage).toBe(true)

    // Switching to image sky with available project images auto-selects the first image.
    const populatedSwitch = applySkyKindSelection(createDefaultSky3D(), 'image', images)
    expect(populatedSwitch.nextSky?.kind).toBe('image')
    expect(populatedSwitch.nextSky?.mediaId).toBe('img-sky')

    // Clearing the sky image resets mediaId and switches back to solid sky cleanly.
    const cleared = clearSkyImageState(populatedSwitch.nextSky!)
    expect(cleared.kind).toBe('solid')
    expect(cleared.mediaId).toBe('')

    const env = hydrateScene3DEnvironment({
      linearShading: false,
      sky: { ...createDefaultSky3D(), kind: 'image', mediaId: 'img-sky', rotationDeg: 45 },
    })
    const html = renderToStaticMarkup(
      <Scene3DEnvironmentPanel scope="test" environment={env} onChange={() => {}} availableImages={images} />,
    )
    expect(html).toContain('data-testid="scene3d-sky-image"')
    expect(html).toContain('data-testid="scene3d-sky-image-clear"')
    expect(html).toContain('data-testid="scene3d-sky-rotation"')
    expect(html).toContain('sunset.hdr')
    expect(html).toContain('clouds.png')
    expect(html).toContain('value="45"')
  })

  it('hides LayerMaterialInspector for layers Rust setMaterial3d refuses and shows it for valid 3D layers', () => {
    expect(supportsLayerMaterial3D({ type: 'image', is3d: true, hasExtrusion: false })).toBe(true)
    expect(supportsLayerMaterial3D({ type: 'controller', is3d: true, hasExtrusion: false })).toBe(false)
    expect(supportsLayerMaterial3D({ type: 'null', is3d: true, hasExtrusion: false })).toBe(false)
    expect(supportsLayerMaterial3D({ type: 'adjustment', is3d: true, hasExtrusion: false })).toBe(false)
    expect(supportsLayerMaterial3D({ type: 'shape', isMask: true, is3d: true, hasExtrusion: false })).toBe(false)
    expect(supportsLayerMaterial3D({ type: 'gltf', isGltf: true, is3d: true, hasExtrusion: false })).toBe(false)
    expect(supportsLayerMaterial3D({ type: 'shape', is3d: true, hasExtrusion: true })).toBe(false)
    expect(supportsLayerMaterial3D({ type: 'image', is3d: false, hasExtrusion: false })).toBe(false)
    const renderSection = (item: TimelineItem, extraDoc: Record<string, unknown> = {}) => {
      useSessionStore.setState({
        lastCommittedDoc: {
          schemaVersion: '2.1',
          id: 'p1',
          name: 'p1',
          metadata: { width: 1280, height: 720, fps: 30 },
          timeline: {
            tracks: [{ id: 't1', kind: 'video', order: 0, items: [] }],
            items: [{ ...item, transform3d: { is3d: true }, ...extraDoc }],
            transitions: [],
            keyframes: [],
          },
        } as unknown as ReturnType<typeof useSessionStore.getState>['lastCommittedDoc'],
      })
      return renderToStaticMarkup(
        <TooltipProvider>
          <Scene3DSection items={[item]} />
        </TooltipProvider>,
      )
    }

    const controllerItem: TimelineItem = {
      id: 'ctrl-3d',
      type: 'controller',
      controllerKind: 'null',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Null 1',
      transform: { x: 0, y: 0, width: 100, height: 100, rotation: 0, opacity: 1 },
    }
    const adjustmentItem: TimelineItem = {
      id: 'adj-3d',
      type: 'adjustment',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Adjustment',
      effects: [],
    }
    const maskShapeItem: TimelineItem = {
      id: 'mask-3d',
      type: 'shape',
      shapeType: 'rectangle',
      isMask: true,
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Mask',
      fillColor: '#ffffff',
    }
    const extrudedShapeItem: TimelineItem = {
      id: 'ext-3d',
      type: 'shape',
      shapeType: 'rectangle',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Extruded',
      fillColor: '#ffffff',
    }
    const validImageItem: TimelineItem = {
      id: 'img-3d',
      type: 'image',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Photo.png',
      src: '',
      mediaId: 'm-1',
    }

    expect(renderSection(validImageItem)).toContain('data-testid="scene3d-layer-material-inspector"')
    expect(renderSection(controllerItem)).not.toContain('data-testid="scene3d-layer-material-inspector"')
    expect(renderSection(adjustmentItem)).not.toContain('data-testid="scene3d-layer-material-inspector"')
    expect(renderSection(maskShapeItem)).not.toContain('data-testid="scene3d-layer-material-inspector"')
    expect(renderSection(extrudedShapeItem, { extrusion: { depth: 20 } })).not.toContain(
      'data-testid="scene3d-layer-material-inspector"',
    )
    expect(renderSection(validImageItem, { type: 'null' })).not.toContain(
      'data-testid="scene3d-layer-material-inspector"',
    )
    useSessionStore.setState({ lastCommittedDoc: null })
  })

  it('diffs light patches to changed fields only and returns null when unchanged', () => {
    const base = createDefaultLight3D('spot-diff', 'spot')
    expect(lightDiffPatch(base, { ...base, color: [...base.color], position: [...base.position] })).toBeNull()

    expect(lightDiffPatch(base, { ...base, intensity: 2.5 })).toEqual({ intensity: 2.5 })
    expect(lightDiffPatch(base, { ...base, position: [10, -400, -600] })).toEqual({
      position: [10, -400, -600],
    })
    expect(lightDiffPatch(base, { ...base, shadowResolution: 2048 })).toEqual({
      shadowResolution: 2048,
    })
    expect(lightDiffPatch({ ...base, shadowResolution: 2048 }, { ...base, shadowResolution: 1024 })).toEqual({
      shadowResolution: 0,
    })
  })

  it('diffs scene environment commands to changed fields only and preserves fog density on unrelated edits', () => {
    const prev = hydrateScene3DEnvironment({
      linearShading: false,
      sky: { ...createDefaultSky3D(), kind: 'gradient', intensity: 1 },
      fog: { ...createDefaultFog3D(), mode: 'exponential', start: 400, end: 2200, density: 0.002 },
      motionBlur: { ...createDefaultMotionBlur3D(), shutterDegrees: 180, shutterPhase: -90 },
    })
    expect(sceneEnvironmentCommand(prev, null, prev)).toBeNull()

    expect(
      sceneEnvironmentCommand({ ...prev, linearShading: true }, 'comp-1', prev),
    ).toEqual({
      op: 'setScene3dSettings',
      composition_id: 'comp-1',
      patch: { linearShading: true },
    })

    // Editing fog.start must not send fog.end, so Rust preserves fog.density.
    expect(
      sceneEnvironmentCommand(
        { ...prev, fog: { ...prev.fog!, start: 500 } },
        null,
        prev,
      ),
    ).toEqual({
      op: 'setScene3dSettings',
      patch: { fog: { start: 500 } },
    })

    // Dropping fog.density must send end so Rust clears density.
    expect(
      sceneEnvironmentCommand(
        { ...prev, fog: { ...prev.fog!, density: undefined } },
        null,
        prev,
      ),
    ).toEqual({
      op: 'setScene3dSettings',
      patch: { fog: { end: 2200 } },
    })

    // Editing shutterDegrees alone omits shutterPhase so Rust keeps shutter centered.
    expect(
      sceneEnvironmentCommand(
        { ...prev, motionBlur: { ...prev.motionBlur!, shutterDegrees: 270 } },
        null,
        prev,
      ),
    ).toEqual({
      op: 'setScene3dSettings',
      patch: { motionBlur: { shutterDegrees: 270 } },
    })

    // Disabling sky sends only sky.enabled = false.
    expect(
      sceneEnvironmentCommand({ ...prev, sky: null }, null, prev),
    ).toEqual({
      op: 'setScene3dSettings',
      patch: { sky: { enabled: false } },
    })
  })

  it('evaluates animated light fields at the playhead and builds frame-scoped updateLight3d commands', () => {
    const base = {
      ...createDefaultLight3D('spot-kf', 'spot'),
      from: 10,
      durationInFrames: 60,
      intensity: 1.0,
      coneFeather: 0.2,
    }
    const evaluated = {
      world: null,
      local: null,
      properties: {
        lightIntensity: 3.25,
        lightConeFeather: 0.65,
        lightColor: [0.8, 0.4, 0.2, 1],
        x: 150,
      },
    }
    const shown = lightAtPlayhead({
      light: base,
      frame: 25,
      evaluated,
      keyframes: undefined,
    })
    expect(shown.intensity).toBe(3.25)
    expect(shown.coneFeather).toBe(0.65)
    expect(shown.color).toEqual([0.8, 0.4, 0.2])
    expect(shown.position[0]).toBe(150)

    const cmd = lightEditCommand({
      shown,
      next: { ...shown, intensity: 4.5 },
      frame: 25,
      compositionId: 'comp-a',
    })
    expect(cmd).toEqual({
      op: 'updateLight3d',
      composition_id: 'comp-a',
      light_id: 'spot-kf',
      frame: 25,
      patch: { intensity: 4.5 },
    })

    // Renders LightFields with keyframe diamonds for animatable properties.
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <LightFields stored={base} parents={[]} compositionId={null} onRemove={() => {}} />
      </TooltipProvider>,
    )
    expect(html).toContain('data-keyframe-property="lightColor"')
    expect(html).toContain('data-keyframe-property="lightIntensity"')
    expect(html).toContain('data-keyframe-property="x"')
    expect(html).toContain('data-keyframe-property="lightTargetX"')
    expect(html).toContain('data-keyframe-property="lightConeAngle"')
    expect(html).toContain('data-keyframe-property="lightConeFeather"')
    expect(html).toContain('data-testid="scene3d-light-show-keyframes"')
  })
})
