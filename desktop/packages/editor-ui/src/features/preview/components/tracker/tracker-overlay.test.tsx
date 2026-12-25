import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import {
  DEFAULT_PLANAR_TRACK_SETTINGS,
  DEFAULT_POINT_TRACK_SETTINGS,
  TRACKER_OVERLAY_PADDING,
  buildApplyMaskTrackCommand,
  buildApplyPlanarTrackCommand,
  buildApplyPointTrackCommand,
  canvasPointToSourcePoint,
  canvasRadiusToSourceRadius,
  canvasToProject,
  clampPointBox,
  createDefaultPlanarQuad,
  createDefaultPointBox,
  hitTestPlanarQuad,
  hitTestPointBox,
  mapPlanarCurveToCanvas,
  mapPointCurveToCanvas,
  perspectiveGridLines,
  projectToCanvas,
  projectUnitSquarePoint,
  resolveTrackerClipPlacement,
  solveUnitSquareHomography,
  sourcePointToCanvasPoint,
  TrackerControls,
  useTrackerStore,
} from './index'
import type { TimelineItem } from '@/types/timeline'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, params?: Record<string, unknown>) =>
    params ? `${key}:${JSON.stringify(params)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

// React's renderToStaticMarkup reads Zustand's getServerSnapshot (initial state) instead of live state.
vi.mock('./tracker-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./tracker-store')>()
  const store = actual.useTrackerStore
  const useLiveTrackerStore = Object.assign(
    <T,>(selector: (state: ReturnType<typeof store.getState>) => T) => selector(store.getState()),
    store,
  )
  return { ...actual, useTrackerStore: useLiveTrackerStore }
})

const trackerLocaleModules = import.meta.glob<{ default: Record<string, unknown> }>(
  '../../../../i18n/locales/partials/*/tracker.json',
  { eager: true },
)

function flattenKeys(obj: Record<string, unknown>, prefix = ''): string[] {
  const keys: string[] = []
  for (const [k, v] of Object.entries(obj)) {
    const full = prefix ? `${prefix}.${k}` : k
    if (typeof v === 'object' && v !== null && !Array.isArray(v)) {
      keys.push(...flattenKeys(v as Record<string, unknown>, full))
    } else {
      keys.push(full)
    }
  }
  return keys.sort()
}

describe('tracker-geometry', () => {
  it('round-trips project and canvas coordinates cleanly', () => {
    const pt: [number, number] = [320.5, 180.25]
    const canvas = projectToCanvas(pt, 0.5, TRACKER_OVERLAY_PADDING)
    const back = canvasToProject(canvas, 0.5, TRACKER_OVERLAY_PADDING)
    expect(back[0]).toBeCloseTo(pt[0], 6)
    expect(back[1]).toBeCloseTo(pt[1], 6)
  })

  it('solves projective unit-square homography and builds perspective grid lines', () => {
    const quad = {
      topLeft: [220, 140] as [number, number],
      topRight: [540, 110] as [number, number],
      bottomRight: [600, 420] as [number, number],
      bottomLeft: [180, 390] as [number, number],
    }
    const h = solveUnitSquareHomography(quad)
    expect(h).not.toBeNull()
    expect(projectUnitSquarePoint(h!, 0, 0)![0]).toBeCloseTo(quad.topLeft[0], 6)
    expect(projectUnitSquarePoint(h!, 1, 0)![1]).toBeCloseTo(quad.topRight[1], 6)
    expect(projectUnitSquarePoint(h!, 1, 1)![0]).toBeCloseTo(quad.bottomRight[0], 6)
    expect(projectUnitSquarePoint(h!, 0, 1)![1]).toBeCloseTo(quad.bottomLeft[1], 6)

    const lines = perspectiveGridLines(quad, 4)
    expect(lines).toHaveLength(6)
  })

  it('hit-tests point tracker center, pattern corner, and search corner', () => {
    const box = createDefaultPointBox({ width: 1000, height: 1000 })
    const scale = 1
    const [cx, cy] = projectToCanvas(box.center, scale)
    expect(hitTestPointBox(cx, cy, box, scale)).toBe('center')
    expect(hitTestPointBox(cx + box.patternRadius, cy + box.patternRadius, box, scale)).toBe(
      'pattern',
    )
    expect(hitTestPointBox(cx + box.searchRadius, cy + box.searchRadius, box, scale)).toBe(
      'search',
    )
    expect(hitTestPointBox(cx + box.searchRadius + 40, cy, box, scale)).toBeNull()
  })

  it('hit-tests planar quad corners and interior body', () => {
    const quad = createDefaultPlanarQuad({ width: 1000, height: 1000 })
    const scale = 1
    const tl = projectToCanvas(quad.topLeft, scale)
    expect(hitTestPlanarQuad(tl[0], tl[1], quad, scale)).toBe('topLeft')
    const center = projectToCanvas([500, 500], scale)
    expect(hitTestPlanarQuad(center[0], center[1], quad, scale)).toBe('body')
    const outside = projectToCanvas([20, 20], scale)
    expect(hitTestPlanarQuad(outside[0], outside[1], quad, scale)).toBeNull()
  })

  it('clamps point box radii so search region always exceeds pattern region', () => {
    const clamped = clampPointBox(
      { center: [-50, 2000], patternRadius: 40, searchRadius: 20 },
      { width: 1280, height: 720 },
    )
    expect(clamped.center).toEqual([0, 720])
    expect(clamped.searchRadius).toBeGreaterThan(clamped.patternRadius)
  })
})

describe('tracker-store & command builders', () => {
  beforeEach(() => {
    useTrackerStore.getState().stopSession()
    useTrackerStore.getState().clearSamples()
  })

  it('switches bind target defaults when changing tracker mode', () => {
    const store = useTrackerStore.getState()
    store.startSession('clip-1', { width: 1920, height: 1080 }, 'point')
    expect(useTrackerStore.getState().isActive).toBe(true)
    expect(useTrackerStore.getState().bindTarget).toBe('transform')

    useTrackerStore.getState().setMode('planar')
    expect(useTrackerStore.getState().bindTarget).toBe('corner-pin')

    useTrackerStore.getState().setMode('mask')
    expect(useTrackerStore.getState().bindTarget).toBe('mask-path')
  })

  it('builds typed Session commands matching Rust schema', () => {
    const pointCmd = buildApplyPointTrackCommand({
      itemId: 'clip-1',
      target: 'stabilize',
      referenceFrame: 0,
      referencePosition: [100, 200],
      samples: [{ frame: 0, position: [100, 200], confidence: 1, occluded: false }],
    })
    expect(pointCmd.op).toBe('applyPointTrack')
    expect(pointCmd.target.kind).toBe('stabilize')

    const quad = createDefaultPlanarQuad({ width: 1280, height: 720 })
    const planarCmd = buildApplyPlanarTrackCommand({
      itemId: 'clip-2',
      referenceFrame: 0,
      referenceQuad: quad,
      samples: [],
    })
    expect(planarCmd.op).toBe('applyPlanarTrack')
    expect(planarCmd.curve.referenceQuad).toHaveLength(4)

    const maskCmd = buildApplyMaskTrackCommand({
      itemId: 'mask-1',
      referenceFrame: 0,
      width: 1280,
      height: 720,
      samples: [],
    })
    expect(maskCmd.op).toBe('applyMaskTrack')
    expect(maskCmd.curve.width).toBe(1280)

    const effectCmd = buildApplyPointTrackCommand({
      itemId: 'clip-1',
      target: 'effect-point',
      effectTarget: {
        gpuEffectType: 'gpu-twirl',
        effectId: 'fx-1',
        paramX: 'centerX',
        paramY: 'centerY',
        normalizeWidth: 1920,
        normalizeHeight: 1080,
      },
      referenceFrame: 0,
      referencePosition: [960, 540],
      samples: [{ frame: 0, position: [960, 540], confidence: 0.9, occluded: false }],
    })
    expect(effectCmd.target).toEqual({
      kind: 'effectPoint',
      gpuEffectType: 'gpu-twirl',
      effectId: 'fx-1',
      paramX: 'centerX',
      paramY: 'centerY',
      normalizeWidth: 1920,
      normalizeHeight: 1080,
    })
  })

  it('clamps tracker settings to engine limits, syncs box radii, and resets to defaults', () => {
    const store = useTrackerStore.getState()
    store.startSession('clip-1', { width: 1280, height: 720 }, 'point')
    expect(useTrackerStore.getState().pointSettings).toEqual(DEFAULT_POINT_TRACK_SETTINGS)

    useTrackerStore.getState().updatePointSettings({
      patternRadius: 99,
      searchRadius: 999,
      pyramidLevels: 12,
      maxIterations: 2,
      updateTemplate: true,
    })
    const ps = useTrackerStore.getState().pointSettings
    expect(ps.patternRadius).toBe(16)
    expect(ps.searchRadius).toBe(128)
    expect(ps.pyramidLevels).toBe(6)
    expect(ps.maxIterations).toBe(4)
    expect(ps.updateTemplate).toBe(true)
    expect(useTrackerStore.getState().pointA.patternRadius).toBe(16)
    expect(useTrackerStore.getState().pointA.searchRadius).toBe(128)

    useTrackerStore.getState().setPointA(
      { center: [400, 300], patternRadius: 9, searchRadius: 44 },
      { width: 1280, height: 720 },
    )
    expect(useTrackerStore.getState().pointSettings.patternRadius).toBe(9)
    expect(useTrackerStore.getState().pointSettings.searchRadius).toBe(44)

    useTrackerStore.getState().updatePlanarSettings({
      gridCols: 20,
      gridRows: 1,
      ransacIterations: 2000,
    })
    const pl = useTrackerStore.getState().planarSettings
    expect(pl.gridCols).toBe(10)
    expect(pl.gridRows).toBe(3)
    expect(pl.ransacIterations).toBe(512)

    useTrackerStore.getState().resetSettings()
    expect(useTrackerStore.getState().pointSettings).toEqual(DEFAULT_POINT_TRACK_SETTINGS)
    expect(useTrackerStore.getState().planarSettings).toEqual(DEFAULT_PLANAR_TRACK_SETTINGS)
    expect(useTrackerStore.getState().pointA.patternRadius).toBe(
      DEFAULT_POINT_TRACK_SETTINGS.patternRadius,
    )
  })
})

describe('tracker-coords (canvas <-> native source mapping)', () => {
  it('maps offset, scaled, and rotated clips accurately between canvas and source pixels', () => {
    const item = {
      id: 'clip-pip',
      type: 'video',
      trackId: 't0',
      from: 0,
      durationInFrames: 60,
      label: 'PiP',
      src: 'a.mp4',
      transform: {
        x: 200,
        y: -100,
        width: 640,
        height: 360,
        rotation: 90,
      },
    } as unknown as TimelineItem
    const canvas = { width: 1920, height: 1080 }
    const source = { width: 3840, height: 2160 }
    const placement = resolveTrackerClipPlacement(item, canvas, source)

    // Center of clip on canvas is (960 + 200, 540 - 100) = (1160, 440) -> source center (1920, 1080)
    const srcCenter = canvasPointToSourcePoint([1160, 440], placement, source)
    expect(srcCenter[0]).toBeCloseTo(1920, 4)
    expect(srcCenter[1]).toBeCloseTo(1080, 4)

    // Arbitrary canvas point round-trips cleanly through native source space and back
    const sampleCanvas: [number, number] = [1250, 510]
    const toSrc = canvasPointToSourcePoint(sampleCanvas, placement, source)
    const backCanvas = sourcePointToCanvasPoint(toSrc, placement, source)
    expect(backCanvas[0]).toBeCloseTo(sampleCanvas[0], 5)
    expect(backCanvas[1]).toBeCloseTo(sampleCanvas[1], 5)
    // 640x360 placement of a 3840x2160 source has 6x source-to-canvas radius scaling
    expect(canvasRadiusToSourceRadius(10, placement, source)).toBe(60)

    // Curve helpers map returned source-space tracks back into canvas coordinates
    const mappedPoint = mapPointCurveToCanvas(
      {
        referenceFrame: 0,
        referencePosition: [1920, 1080],
        samples: [{ frame: 5, position: toSrc, confidence: 0.9, occluded: false }],
      },
      placement,
      source,
    )
    expect('referencePosition' in mappedPoint).toBe(true)
    if ('referencePosition' in mappedPoint) {
      expect(mappedPoint.referencePosition[0]).toBeCloseTo(1160, 4)
      expect(mappedPoint.referencePosition[1]).toBeCloseTo(440, 4)
      expect(mappedPoint.samples[0]!.position[0]).toBeCloseTo(sampleCanvas[0], 4)
      expect(mappedPoint.samples[0]!.position[1]).toBeCloseTo(sampleCanvas[1], 4)
    }

    const mappedPlanar = mapPlanarCurveToCanvas(
      {
        referenceFrame: 0,
        referenceQuad: [
          [0, 0],
          [3840, 0],
          [3840, 2160],
          [0, 2160],
        ],
        samples: [],
      },
      placement,
      source,
    )
    expect(mappedPlanar.referenceQuad).toHaveLength(4)
  })
})

describe('TrackerControls & 10-locale completeness', () => {
  beforeEach(() => {
    useTrackerStore.getState().startSession('clip-1', { width: 1920, height: 1080 }, 'planar')
    useTrackerStore.getState().setTrackedSamples([
      { frame: 0, confidence: 0.96, occluded: false },
    ])
  })

  it('renders mode buttons, transport buttons, bind target selector, grid toggle, and confidence', () => {
    const html = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(html).toContain('data-testid="tracker-controls-bar"')
    expect(html).toContain('data-testid="tracker-mode-point"')
    expect(html).toContain('data-testid="tracker-mode-two-point"')
    expect(html).toContain('data-testid="tracker-mode-planar"')
    expect(html).toContain('data-testid="tracker-mode-mask"')
    expect(html).toContain('data-testid="tracker-track-backward"')
    expect(html).toContain('data-testid="tracker-step-backward"')
    expect(html).toContain('data-testid="tracker-step-forward"')
    expect(html).toContain('data-testid="tracker-track-forward"')
    expect(html).toContain('data-testid="tracker-bind-target"')
    expect(html).toContain('data-testid="tracker-toggle-grid"')
    expect(html).toContain('data-testid="tracker-apply"')
    expect(html).toContain('data-testid="tracker-confidence"')
    expect(html).toContain('data-testid="tracker-settings-toggle"')
    expect(html).not.toContain('data-testid="tracker-settings-panel"')
  })

  it('renders mode-specific tracker settings when expanded and effect-point selector states', () => {
    // Planar mode settings
    const planarHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        defaultSettingsOpen
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(planarHtml).toContain('data-testid="tracker-settings-panel"')
    expect(planarHtml).toContain('data-testid="tracker-setting-grid-cols"')
    expect(planarHtml).toContain('data-testid="tracker-setting-ransac-iterations"')
    expect(planarHtml).toContain('data-testid="tracker-settings-reset"')

    // Point mode settings + effect-point empty hint
    useTrackerStore.getState().setMode('point')
    useTrackerStore.getState().setBindTarget('effect-point')
    const emptyEffectHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        defaultSettingsOpen
        spatialEffects={[]}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(emptyEffectHtml).toContain('data-testid="tracker-setting-pattern-radius"')
    expect(emptyEffectHtml).toContain('data-testid="tracker-setting-update-template"')
    expect(emptyEffectHtml).toContain('data-testid="tracker-effect-target"')
    expect(emptyEffectHtml).toContain('data-testid="tracker-effect-target-hint"')

    // Effect-point populated dropdown (no empty hint)
    const withEffectHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        defaultSettingsOpen
        spatialEffects={[
          {
            id: 'fx-twirl',
            gpuEffectType: 'gpu-twirl',
            label: 'Twirl',
            paramX: 'centerX',
            paramY: 'centerY',
          },
        ]}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(withEffectHtml).toContain('data-testid="tracker-effect-target"')
    expect(withEffectHtml).toContain('Twirl')
    expect(withEffectHtml).not.toContain('data-testid="tracker-effect-target-hint"')

    // Vertical hierarchy: Apply to -> Effect -> Settings toggle -> Settings panel -> Apply action bar
    const bindIdx = withEffectHtml.indexOf('data-testid="tracker-bind-target"')
    const effectIdx = withEffectHtml.indexOf('data-testid="tracker-effect-target"')
    const settingsToggleIdx = withEffectHtml.indexOf('data-testid="tracker-settings-toggle"')
    const settingsPanelIdx = withEffectHtml.indexOf('data-testid="tracker-settings-panel"')
    const applyIdx = withEffectHtml.indexOf('data-testid="tracker-apply"')
    expect(bindIdx).toBeLessThan(effectIdx)
    expect(effectIdx).toBeLessThan(settingsToggleIdx)
    expect(settingsToggleIdx).toBeLessThan(settingsPanelIdx)
    expect(settingsPanelIdx).toBeLessThan(applyIdx)
  })

  it('filters Apply to options by mode and explains why Apply is disabled', () => {
    // Point mode only offers transform, stabilize, effect-point (not corner-pin / mask-path)
    useTrackerStore.getState().setMode('point')
    useTrackerStore.getState().clearSamples()
    const pointNoSamplesHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(pointNoSamplesHtml).toContain('value="transform"')
    expect(pointNoSamplesHtml).toContain('value="stabilize"')
    expect(pointNoSamplesHtml).toContain('value="effect-point"')
    expect(pointNoSamplesHtml).not.toContain('value="corner-pin"')
    expect(pointNoSamplesHtml).not.toContain('value="mask-path"')
    expect(pointNoSamplesHtml).toContain('title="tracker.actions.applyDisabledNoSamples"')

    // Effect-point with no compatible effect explains missing effect
    useTrackerStore.getState().setBindTarget('effect-point')
    const pointNoEffectHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        spatialEffects={[]}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(pointNoEffectHtml).toContain('title="tracker.actions.applyDisabledNoEffect"')

    // Planar mode only offers corner-pin; Mask mode only offers mask-path
    useTrackerStore.getState().setMode('planar')
    const planarHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(planarHtml).toContain('value="corner-pin"')
    expect(planarHtml).not.toContain('value="effect-point"')

    useTrackerStore.getState().setMode('mask')
    const maskHtml = renderToStaticMarkup(
      <TrackerControls
        projectSize={{ width: 1920, height: 1080 }}
        onTrack={vi.fn()}
        onStep={vi.fn()}
        onApply={vi.fn()}
      />,
    )
    expect(maskHtml).toContain('value="mask-path"')
    expect(maskHtml).not.toContain('value="corner-pin"')
  })

  it('commits multi-digit point and planar tracker settings cleanly', () => {
    useTrackerStore.getState().startSession('clip-1', { width: 1280, height: 720 }, 'point')
    useTrackerStore.getState().updatePointSettings({ searchRadius: 48 })
    expect(useTrackerStore.getState().pointSettings.searchRadius).toBe(48)

    useTrackerStore.getState().updatePlanarSettings({ ransacIterations: 256 })
    expect(useTrackerStore.getState().planarSettings.ransacIterations).toBe(256)
  })

  it('ships complete, identical tracker.json translations across all 10 locales', () => {
    const expectedLocales = ['de', 'en', 'es', 'fr', 'it', 'ja', 'ko', 'pt-BR', 'tr', 'zh']
    const byLocale = new Map<string, Record<string, unknown>>()
    for (const [path, mod] of Object.entries(trackerLocaleModules)) {
      const match = path.match(/partials\/([^/]+)\/tracker\.json$/)
      if (match) {
        byLocale.set(match[1]!, mod.default)
      }
    }
    expect([...byLocale.keys()].sort()).toEqual(expectedLocales)
    const enKeys = flattenKeys(byLocale.get('en')!)
    expect(enKeys.length).toBeGreaterThanOrEqual(22)
    for (const locale of expectedLocales) {
      const tree = byLocale.get(locale)!
      expect(flattenKeys(tree)).toEqual(enKeys)
    }
    const enTracker = (byLocale.get('en') as { tracker: { settings: { forwardBackwardThreshold: string } } }).tracker
    const itTracker = (byLocale.get('it') as { tracker: { settings: { forwardBackwardThreshold: string } } }).tracker
    expect(enTracker.settings.forwardBackwardThreshold).toBe('Drift limit')
    expect(itTracker.settings.forwardBackwardThreshold).toBe('Limite deriva')
  })
})
