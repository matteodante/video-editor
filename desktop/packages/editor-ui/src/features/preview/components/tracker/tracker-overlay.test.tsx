import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import {
  TRACKER_OVERLAY_PADDING,
  buildApplyMaskTrackCommand,
  buildApplyPlanarTrackCommand,
  buildApplyPointTrackCommand,
  canvasToProject,
  clampPointBox,
  createDefaultPlanarQuad,
  createDefaultPointBox,
  hitTestPlanarQuad,
  hitTestPointBox,
  perspectiveGridLines,
  projectToCanvas,
  projectUnitSquarePoint,
  solveUnitSquareHomography,
  TrackerControls,
  useTrackerStore,
} from './index'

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
    expect(enKeys.length).toBeGreaterThanOrEqual(20)
    for (const locale of expectedLocales) {
      const tree = byLocale.get(locale)!
      expect(flattenKeys(tree)).toEqual(enKeys)
    }
  })
})
