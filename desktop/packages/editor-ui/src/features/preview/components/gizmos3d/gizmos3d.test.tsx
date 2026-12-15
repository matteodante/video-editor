import type { ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  applyCameraDollyDrag,
  applyCameraOrbitDrag,
  applyCameraPanDrag,
  CameraViewSwitcher,
  computeGizmoAxisDelta,
  createDefaultTransform3D,
  DEFAULT_CUSTOM_ORBIT,
  hydrateTransform3DFromRecord,
  projectPointToViewport,
  projectRotationRingPoints,
  resolveCameraViewProj,
  Scene3DInspector,
  ViewportGizmo3D,
  type Camera3DState,
  type Transform3DState,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

vi.mock('@/components/ui/button', () => ({
  Button: ({
    children,
    variant: _variant,
    size: _size,
    ...rest
  }: {
    children?: ReactNode
    variant?: string
    size?: string
    onClick?: () => void
  }) => <button {...rest}>{children}</button>,
}))

const SAMPLE_TRANSFORM: Transform3DState = {
  is3d: true,
  collapseTransformations: true,
  position: [0, 0, 0],
  anchor: [0, 0, 0],
  scale: [100, 100, 100],
  rotation: [15, -25, 0],
  orientation: [0, 0, 0],
}

const SAMPLE_CAMERA: Camera3DState = {
  id: 'cam-1',
  name: 'Main Camera',
  mode: 'twoNode',
  position: [0, 0, -1600],
  pointOfInterest: [0, 0, 0],
  orientation: [0, 0, 0],
  rotation: [0, 0, 0],
  focalLengthMm: 50,
  filmSizeMm: 36,
  nearPlane: 1,
  farPlane: 100_000,
  dof: {
    enabled: true,
    focusDistance: 1600,
    aperture: 35,
    blurLevel: 1.0,
    fStop: 2.8,
  },
  enabled: true,
}

describe('gizmos3d math & projection', () => {
  it('projects z=0 canvas corners accurately through the active camera', () => {
    const { viewProj } = resolveCameraViewProj('activeCamera', [1920, 1080])
    const center = projectPointToViewport(viewProj, [0, 0, 0], [1920, 1080])
    expect(center).not.toBeNull()
    expect(center!.x).toBeCloseTo(960, 1)
    expect(center!.y).toBeCloseTo(540, 1)

    const topRight = projectPointToViewport(viewProj, [960, -540, 0], [1920, 1080])
    expect(topRight).not.toBeNull()
    expect(topRight!.x).toBeCloseTo(1920, 1)
    expect(topRight!.y).toBeCloseTo(0, 1)
  })

  it('produces distinct orthographic Top view separation along Z', () => {
    const { viewProj } = resolveCameraViewProj('top', [1280, 720])
    const front = projectPointToViewport(viewProj, [0, 0, -200], [1280, 720])
    const back = projectPointToViewport(viewProj, [0, 0, 200], [1280, 720])
    expect(front).not.toBeNull()
    expect(back).not.toBeNull()
    // In Top view, +Z projects higher (smaller y) than -Z.
    expect(back!.y).toBeLessThan(front!.y - 20)
  })

  it('updates orbit, pan, and dolly controls predictably within safe bounds', () => {
    const orbited = applyCameraOrbitDrag(DEFAULT_CUSTOM_ORBIT, 100, 400)
    expect(orbited.pitchDeg).toBeLessThanOrEqual(85)
    expect(orbited.yawDeg).not.toBe(DEFAULT_CUSTOM_ORBIT.yawDeg)

    const panned = applyCameraPanDrag(DEFAULT_CUSTOM_ORBIT, 50, -30)
    expect(panned.target[1]).toBeGreaterThan(DEFAULT_CUSTOM_ORBIT.target[1])

    const zoomedIn = applyCameraDollyDrag(DEFAULT_CUSTOM_ORBIT, -200)
    expect(zoomedIn.distance).toBeLessThan(DEFAULT_CUSTOM_ORBIT.distance)
    expect(zoomedIn.distance).toBeGreaterThanOrEqual(50)
  })

  it('projects rotation rings and axis drag deltas accurately', () => {
    const { viewProj } = resolveCameraViewProj('customView1', [1280, 720])
    const ring = projectRotationRingPoints(viewProj, [0, 0, 0], 'y', 120, [1280, 720], 24)
    expect(ring.length).toBe(25)

    const { viewProj: frontVp } = resolveCameraViewProj('activeCamera', [1280, 720])
    const dxWorld = computeGizmoAxisDelta(frontVp, [0, 0, 0], 'x', [100, 0], [1280, 720], 100)
    expect(dxWorld).toBeCloseTo(100, 0)
  })
})

describe('gizmos3d React components', () => {
  it('renders translate, rotate, and scale 3D gizmos', () => {
    const htmlTranslate = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1280, 720]}
        canvasSize={[1280, 720]}
        viewPreset="customView1"
        gizmoMode="translate"
        transform={SAMPLE_TRANSFORM}
        onTransformChange={() => {}}
      />,
    )
    expect(htmlTranslate).toContain('data-testid="viewport-gizmo-3d"')
    expect(htmlTranslate).toContain('data-gizmo="3d"')
    expect(htmlTranslate).toContain('data-testid="gizmo3d-translate-x"')
    expect(htmlTranslate).toContain('data-testid="gizmo3d-translate-y"')
    expect(htmlTranslate).toContain('data-testid="gizmo3d-translate-z"')
    expect(htmlTranslate).toContain('stroke-width="16"')

    const htmlRotate = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1280, 720]}
        canvasSize={[1280, 720]}
        viewPreset="customView1"
        gizmoMode="rotate"
        transform={SAMPLE_TRANSFORM}
        onTransformChange={() => {}}
      />,
    )
    expect(htmlRotate).toContain('data-testid="gizmo3d-rotate-x"')
    expect(htmlRotate).toContain('data-testid="gizmo3d-rotate-y"')
    expect(htmlRotate).toContain('data-testid="gizmo3d-rotate-z"')

    const htmlScale = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1280, 720]}
        canvasSize={[1280, 720]}
        viewPreset="customView1"
        gizmoMode="scale"
        transform={SAMPLE_TRANSFORM}
        onTransformChange={() => {}}
      />,
    )
    expect(htmlScale).toContain('data-testid="gizmo3d-scale-x"')

    const htmlOffset = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1280, 720]}
        canvasSize={[1280, 720]}
        viewPreset="activeCamera"
        gizmoMode="translate"
        transform={SAMPLE_TRANSFORM}
        displayOrigin={[120, -60, 0]}
        onTransformChange={() => {}}
      />,
    )
    expect(htmlOffset).toContain('cx="760"')
    expect(htmlOffset).toContain('cy="300"')
  })

  it('defaults 3D layer scale to 100 percent matching editor-core::scene3d and hydrates records', () => {
    const def = createDefaultTransform3D(true)
    expect(def.scale).toEqual([100, 100, 100])
    const hydrated = hydrateTransform3DFromRecord({
      id: 'layer-3d',
      transform3d: { is3d: true, position: [25, -10, 40] },
    })
    expect(hydrated.is3d).toBe(true)
    expect(hydrated.position).toEqual([25, -10, 40])
    expect(hydrated.scale).toEqual([100, 100, 100])
  })

  it('renders CameraViewSwitcher with multi-view layout and orbit/pan/dolly controls', () => {
    const html = renderToStaticMarkup(
      <CameraViewSwitcher
        viewPreset="activeCamera"
        layoutMode="twoUpActiveTop"
        gizmoMode="translate"
        cameraNavMode="orbit"
        onViewPresetChange={() => {}}
        onLayoutModeChange={() => {}}
        onGizmoModeChange={() => {}}
        onCameraNavModeChange={() => {}}
        onResetOrbit={() => {}}
      />,
    )
    expect(html).toContain('data-testid="camera-view-switcher"')
    expect(html).toContain('data-testid="scene3d-layout-two-up"')
    expect(html).toContain('aria-pressed="true"')
    expect(html).toContain('scene3d.views.activeCamera')
    expect(html).toContain('scene3d.views.top')
    expect(html).toContain('scene3d.views.front')
    expect(html).toContain('scene3d.views.customView1')
  })

  it('renders Scene3DInspector with 3D layer, Collapse Transformations, 2-node camera, and DoF controls', () => {
    const html = renderToStaticMarkup(
      <Scene3DInspector
        layerTransform={SAMPLE_TRANSFORM}
        camera={SAMPLE_CAMERA}
        onLayerTransformChange={() => {}}
        onCameraChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="scene3d-toggle-is3d"')
    expect(html).toContain('data-testid="scene3d-toggle-collapse"')
    expect(html).toContain('data-testid="scene3d-camera-mode"')
    expect(html).toContain('data-testid="scene3d-cam-poi-x"')
    expect(html).toContain('data-testid="scene3d-dof-toggle"')
    expect(html).toContain('data-testid="scene3d-dof-focus"')
    expect(html).toContain('data-testid="scene3d-dof-aperture"')
  })
})

describe('scene3d i18n coverage across all 10 locales', () => {
  const REQUIRED_KEYS = [
    'scene3d.views.label',
    'scene3d.views.activeCamera',
    'scene3d.views.top',
    'scene3d.views.bottom',
    'scene3d.views.front',
    'scene3d.views.back',
    'scene3d.views.left',
    'scene3d.views.right',
    'scene3d.views.customView1',
    'scene3d.views.customView2',
    'scene3d.views.customView3',
    'scene3d.layout.single',
    'scene3d.layout.twoUpActiveTop',
    'scene3d.gizmos.overlayLabel',
    'scene3d.gizmos.translate',
    'scene3d.gizmos.rotate',
    'scene3d.gizmos.scale',
    'scene3d.cameraNav.orbit',
    'scene3d.cameraNav.pan',
    'scene3d.cameraNav.dolly',
    'scene3d.cameraNav.reset',
    'scene3d.inspector.layerTitle',
    'scene3d.inspector.cameraTitle',
    'scene3d.inspector.enable3d',
    'scene3d.inspector.collapseTransformations',
    'scene3d.inspector.position',
    'scene3d.inspector.anchor',
    'scene3d.inspector.scale',
    'scene3d.inspector.rotation',
    'scene3d.inspector.orientation',
    'scene3d.camera.oneNode',
    'scene3d.camera.twoNode',
    'scene3d.camera.pointOfInterest',
    'scene3d.camera.focalLength',
    'scene3d.dof.enable',
    'scene3d.dof.focusDistance',
    'scene3d.dof.aperture',
    'scene3d.dof.blurLevel',
    'scene3d.dof.fStop',
  ]

  it('provides non-empty translations for every scene3d key in all 10 locales', () => {
    expect(SUPPORTED_LANGUAGE_CODES).toHaveLength(10)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const t = localeTranslator(lang)
      for (const key of REQUIRED_KEYS) {
        const value = t(key)
        expect(value, `missing ${key} in ${lang}`).not.toBe(key)
        expect(value.trim().length, `empty ${key} in ${lang}`).toBeGreaterThan(0)
      }
    }
  })
})
