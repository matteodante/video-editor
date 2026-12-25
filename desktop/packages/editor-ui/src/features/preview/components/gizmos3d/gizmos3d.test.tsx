import type { ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { CameraViewSwitcher, type CameraViewSwitcherProps } from './camera-view-switcher'
import {
  computeGizmoAxisDelta,
  createDefaultTransform3D,
  hydrateTransform3DFromRecord,
  movePointInPicture,
  projectPointToViewport,
  projectRotationRingPoints,
  Scene3DInspector,
  type Camera3DState,
  type Transform3DState,
} from './index'
import { ViewportGizmo3D } from './viewport-gizmo-3d'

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
  from: 0,
  durationInFrames: 90,
  mode: 'twoNode',
  position: [0, 0, -1600],
  pointOfInterest: [0, 0, 0],
  orientation: [0, 0, 0],
  rotation: [0, 0, 0],
  focalLengthMm: 50,
  filmSizeMm: 36,
  zoomPx: null,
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

/** What the engine returns for a 1000x500 canvas seen from z = -1000 with a zoom of 1000 px. */
const FRONT_VIEW = [2, 0, 0, 0, 0, -4, 0, 0, 0, 0, 1, 1, 0, 0, 999, 1000]

describe('gizmos3d math & projection', () => {
  it('applies the matrix of the engine, with the perspective division', () => {
    const at = (x: number, y: number, z: number) =>
      projectPointToViewport(FRONT_VIEW, [x, y, z], [1000, 500])
    expect(at(0, 0, 0)).toMatchObject({ x: 500, y: 250 })
    expect(at(100, -50, 0)).toMatchObject({ x: 600, y: 200 })
    expect(at(100, -50, 1000)).toMatchObject({ x: 550, y: 225 })
    expect(at(0, 0, -1001)).toBeNull()
  })

  it('projects rotation rings and axis drag deltas accurately', () => {
    const ring = projectRotationRingPoints(FRONT_VIEW, [0, 0, 0], 'y', 120, [1000, 500], 24)
    expect(ring.length).toBe(25)

    const dxWorld = computeGizmoAxisDelta(FRONT_VIEW, [0, 0, 0], 'x', [100, 0], [1000, 500], 100)
    expect(dxWorld).toBeCloseTo(100, 0)
  })

  it('moves along an axis that points at the person with a drag up', () => {
    const push = computeGizmoAxisDelta(FRONT_VIEW, [0, 0, 0], 'z', [0, -40], [1000, 500], 100)
    expect(push).toBeCloseTo(40)
  })

  it('takes a point where the pointer goes, as deep as it was', () => {
    const from = [30, -20, 500] as const
    const size = [1000, 500] as const
    const before = projectPointToViewport(FRONT_VIEW, from, size)!
    const moved = movePointInPicture(FRONT_VIEW, from, [70, 35], size)
    const after = projectPointToViewport(FRONT_VIEW, moved, size)!
    expect(after.x - before.x).toBeCloseTo(70)
    expect(after.y - before.y).toBeCloseTo(35)
    expect(moved[2]).toBeCloseTo(500)
  })
})

const NO_DRAG = () => ({ move: () => {}, finish: () => {}, cancel: () => {} })

const bar = (props: Partial<CameraViewSwitcherProps>) =>
  renderToStaticMarkup(
    <CameraViewSwitcher
      viewPreset="activeCamera"
      gizmoMode="translate"
      viewTool={null}
      selected="layer"
      camera="ready"
      onViewPresetChange={() => {}}
      onGizmoModeChange={() => {}}
      onViewToolToggle={() => {}}
      onFit={() => {}}
      onLayerMove={() => {}}
      {...props}
    />,
  )
/** The opening tag of one button of the bar. */
const button = (html: string, testId: string) =>
  html.match(new RegExp(`<button[^>]*data-testid="${testId}"[^>]*>`))?.[0]

describe('gizmos3d React components', () => {
  it('renders translate, rotate, and scale 3D gizmos', () => {
    const htmlTranslate = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1000, 500]}
        viewProj={FRONT_VIEW}
        viewPreset="customView1"
        gizmoMode="translate"
        pose={SAMPLE_TRANSFORM}
        beginDrag={NO_DRAG}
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
        viewportSize={[1000, 500]}
        viewProj={FRONT_VIEW}
        viewPreset="customView1"
        gizmoMode="rotate"
        pose={SAMPLE_TRANSFORM}
        beginDrag={NO_DRAG}
      />,
    )
    expect(htmlRotate).toContain('data-testid="gizmo3d-rotate-x"')
    expect(htmlRotate).toContain('data-testid="gizmo3d-rotate-y"')
    expect(htmlRotate).toContain('data-testid="gizmo3d-rotate-z"')

    const htmlScale = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1000, 500]}
        viewProj={FRONT_VIEW}
        viewPreset="customView1"
        gizmoMode="scale"
        pose={SAMPLE_TRANSFORM}
        beginDrag={NO_DRAG}
      />,
    )
    expect(htmlScale).toContain('data-testid="gizmo3d-scale-x"')

    const htmlOffset = renderToStaticMarkup(
      <ViewportGizmo3D
        viewportSize={[1000, 500]}
        viewProj={FRONT_VIEW}
        viewPreset="activeCamera"
        gizmoMode="translate"
        pose={{ ...SAMPLE_TRANSFORM, position: [120, -60, 0] }}
        beginDrag={NO_DRAG}
      />,
    )
    expect(htmlOffset).toContain('cx="620"')
    expect(htmlOffset).toContain('cy="190"')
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

  it('offers the views, and what the camera can do with the selected layer', () => {
    const html = bar({})
    expect(html).toContain('data-testid="camera-view-switcher"')
    for (const view of ['activeCamera', 'top', 'front', 'customView1']) {
      expect(html).toContain(`scene3d.views.${view}`)
    }
    for (const move of ['scene3d-aim', 'scene3d-frame', 'scene3d-focus-layer']) {
      expect(button(html, move)).toBeDefined()
      expect(button(bar({ selected: null }), move)).toBeUndefined()
      expect(button(bar({ viewPreset: 'top' }), move)).toBeUndefined()
    }
    expect(button(html, 'scene3d-fit')).toBeUndefined()
    expect(button(bar({ viewPreset: 'top' }), 'scene3d-fit')).toBeDefined()
  })

  it('shows either a tool or a gizmo mode as the one in use', () => {
    const withTool = bar({ viewTool: 'orbit' })
    expect(button(withTool, 'scene3d-nav-orbit')).toContain('aria-pressed="true"')
    expect(button(withTool, 'scene3d-gizmo-translate')).toContain('aria-pressed="false"')
    expect(button(bar({}), 'scene3d-gizmo-translate')).toContain('aria-pressed="true"')
  })

  it('says why a button does nothing', () => {
    expect(button(bar({ camera: 'none' }), 'scene3d-nav-pan')).toContain('viewport.noCamera')
    expect(button(bar({ camera: 'locked' }), 'scene3d-nav-pan')).toContain('viewport.cameraLocked')
    expect(button(bar({ viewPreset: 'top' }), 'scene3d-nav-orbit')).toContain('viewport.flatView')
    expect(button(bar({ viewPreset: 'top' }), 'scene3d-nav-roll')).toContain('viewport.rollCameraOnly')
    expect(button(bar({ viewPreset: 'customView1' }), 'scene3d-nav-roll')).toContain('viewport.rollCameraOnly')
    expect(button(bar({ viewPreset: 'activeCamera' }), 'scene3d-nav-roll')).not.toContain('aria-disabled')
    expect(button(bar({ viewPreset: 'top' }), 'scene3d-nav-pan')).not.toContain('aria-disabled')
    expect(button(bar({ selected: 'light' }), 'scene3d-gizmo-rotate')).toContain('lightOnlyMoves')
    expect(button(bar({ selected: 'camera' }), 'scene3d-gizmo-rotate')).not.toContain('aria-disabled')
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
    'scene3d.gizmos.overlayLabel',
    'scene3d.gizmos.translate',
    'scene3d.gizmos.rotate',
    'scene3d.gizmos.scale',
    'scene3d.cameraNav.orbit',
    'scene3d.cameraNav.pan',
    'scene3d.cameraNav.dolly',
    'scene3d.cameraNav.roll',
    'scene3d.viewport.fit',
    'scene3d.viewport.aim',
    'scene3d.viewport.frame',
    'scene3d.viewport.focus',
    'scene3d.viewport.orbitShortcut',
    'scene3d.viewport.panShortcut',
    'scene3d.viewport.dollyShortcut',
    'scene3d.viewport.targetOf',
    'scene3d.viewport.pathKey',
    'scene3d.viewport.noCamera',
    'scene3d.viewport.cameraLocked',
    'scene3d.viewport.flatView',
    'scene3d.viewport.rollCameraOnly',
    'scene3d.viewport.cameraHasNoSize',
    'scene3d.viewport.lightOnlyMoves',
    'scene3d.inspector.layerTitle',
    'scene3d.inspector.cameraTitle',
    'scene3d.inspector.enable3d',
    'scene3d.inspector.collapseTransformations',
    'scene3d.inspector.position',
    'scene3d.inspector.anchor',
    'scene3d.inspector.scale',
    'scene3d.inspector.rotation',
    'scene3d.inspector.orientation',
    'scene3d.inspector.sceneTitle',
    'scene3d.inspector.cameraName',
    'scene3d.inspector.removeCamera',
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
