import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import {
  CameraTrackerOverlay,
  CameraTrackerPanel,
  buildApplyCameraSolveCommand,
  buildProjectedBullseyeRing,
  colorForTrackPoint,
  findNearestCoplanarTriangle,
  overlayCanvasToProject,
  projectSolvePointsAtFrame,
  projectToOverlayCanvas,
  useCameraTrackerStore,
  type CameraSolveResult,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, params?: Record<string, unknown>) =>
    params ? `${key}:${JSON.stringify(params)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

vi.mock('./camera-tracker-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./camera-tracker-store')>()
  const store = actual.useCameraTrackerStore
  const useLiveStore = Object.assign(
    <T,>(selector: (state: ReturnType<typeof store.getState>) => T) => selector(store.getState()),
    store,
  )
  return { ...actual, useCameraTrackerStore: useLiveStore }
})

const cameraTrackerLocaleModules = import.meta.glob<{ default: Record<string, unknown> }>(
  '../../../../i18n/locales/partials/*/camera-tracker.json',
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

function makeSampleSolve(): CameraSolveResult {
  const identityR = [1, 0, 0, 0, 1, 0, 0, 0, 1]
  return {
    width: 1920,
    height: 1080,
    startFrame: 0,
    focalLengthPx: 1600,
    focalLengthMm: 30,
    filmSizeMm: 36,
    principalPoint: [960, 540],
    rmsReprojectionErrorPx: 0.42,
    extractedTrackCount: 120,
    estimatedMemoryBytes: 32_000_000,
    poses: [
      {
        frame: 0,
        position: [0, -300, -1000],
        orientation: [0, 0, 0],
        rotationW2c: identityR,
        translationW2c: [0, 300, 1000],
        reprojectionRmsPx: 0.41,
        inlierCount: 4,
      },
      {
        frame: 1,
        position: [20, -300, -990],
        orientation: [0, -1, 0],
        rotationW2c: identityR,
        translationW2c: [-20, 300, 990],
        reprojectionRmsPx: 0.43,
        inlierCount: 4,
      },
    ],
    points3d: [
      {
        id: 1,
        position: [-150, 0, 0],
        meanReprojectionErrorPx: 0.3,
        observations: [{ frame: 0, position: [720, 1020], reprojectionErrorPx: 0.3 }],
      },
      {
        id: 2,
        position: [150, 0, 0],
        meanReprojectionErrorPx: 0.4,
        observations: [{ frame: 0, position: [1200, 1020], reprojectionErrorPx: 0.4 }],
      },
      {
        id: 3,
        position: [0, 0, 250],
        meanReprojectionErrorPx: 0.5,
        observations: [{ frame: 0, position: [960, 924], reprojectionErrorPx: 0.5 }],
      },
      {
        id: 4,
        position: [0, -200, 100],
        meanReprojectionErrorPx: 0.6,
        observations: [{ frame: 0, position: [960, 685], reprojectionErrorPx: 0.6 }],
      },
    ],
  }
}

describe('camera-tracker geometry & command builder', () => {
  it('round-trips overlay coordinates and projects 3D points accurately', () => {
    const pt: [number, number] = [480.25, 270.5]
    const canvas = projectToOverlayCanvas(pt, 0.5)
    const back = overlayCanvasToProject(canvas, 0.5)
    expect(back[0]).toBeCloseTo(pt[0], 6)
    expect(back[1]).toBeCloseTo(pt[1], 6)

    const solve = makeSampleSolve()
    const projected = projectSolvePointsAtFrame(solve, 0)
    expect(projected).toHaveLength(4)
    expect(projected[0]!.screenPos[0]).toBeCloseTo(960 - 1600 * 0.15, 2)
    expect(projected[0]!.screenPos[1]).toBeCloseTo(540 + 1600 * 0.3, 2)
  })

  it('finds the nearest coplanar triangle for bullseye targeting and projects a 3D ring', () => {
    const solve = makeSampleSolve()
    const projected = projectSolvePointsAtFrame(solve, 0)
    const tri = findNearestCoplanarTriangle([960, 960], projected, 500)
    expect(tri).not.toBeNull()
    expect(tri!.pointIds).toHaveLength(3)

    const ring = buildProjectedBullseyeRing(
      solve.poses[0]!,
      tri!.planeCenter3d,
      tri!.normal3d,
      60,
      solve.focalLengthPx,
      solve.principalPoint,
      16,
    )
    expect(ring).toHaveLength(16)

    expect(colorForTrackPoint(projected[0]!, 800, 1400, 'error')).toBe('#34d399')
    expect(colorForTrackPoint(projected[0]!, 800, 1400, 'depth')).toContain('hsl(')
  })

  it('builds an atomic applyCameraSolve command matching the Rust Session schema', () => {
    const solve = makeSampleSolve()
    const cmd = buildApplyCameraSolveCommand({
      solve,
      cameraId: 'cam-3d-1',
      trackId: 't0',
      spawnTarget: {
        id: 'null-ground-1',
        trackId: 't0',
        kind: { kind: 'null' },
        position: [0, 0, 0],
        orientation: [0, 0, 0],
        scale: [100, 100, 100],
      },
    })
    expect(cmd.op).toBe('applyCameraSolve')
    expect(cmd.cameraId).toBe('cam-3d-1')
    expect(cmd.durationInFrames).toBe(2)
    expect(cmd.keyframes).toHaveLength(2)
    expect(cmd.spawnTarget?.kind.kind).toBe('null')
  })
})

describe('CameraTrackerPanel, CameraTrackerOverlay & 10-locale completeness', () => {
  beforeEach(() => {
    useCameraTrackerStore.getState().clearSolve()
    useCameraTrackerStore.getState().stopSession()
  })

  it('renders panel controls, progress with cancel, and solved RMS badge', () => {
    const store = useCameraTrackerStore.getState()
    store.startSession('clip-1')
    store.setSolving(true)
    store.setProgress({
      progress: 0.65,
      stage: 'bundleAdjustment',
      trackCount: 180,
      solvedFrames: 60,
      totalFrames: 60,
      rmsErrorPx: 0.62,
    })

    const solvingHtml = renderToStaticMarkup(
      <CameraTrackerPanel onTrackCamera={vi.fn()} onCancelSolve={vi.fn()} />,
    )
    expect(solvingHtml).toContain('data-testid="camera-tracker-panel"')
    expect(solvingHtml).toContain('data-testid="camera-tracker-progress"')
    expect(solvingHtml).toContain('data-testid="camera-tracker-cancel-btn"')
    expect(solvingHtml).toContain('cameraTracker.stages.bundleAdjustment')

    store.setSolve(makeSampleSolve())
    store.setSelectedPointIds([1, 2, 3])
    const solvedHtml = renderToStaticMarkup(
      <CameraTrackerPanel onTrackCamera={vi.fn()} onAction={vi.fn()} />,
    )
    expect(solvedHtml).toContain('data-testid="camera-tracker-rms-badge"')
    expect(solvedHtml).toContain('data-testid="camera-tracker-point-size"')
    expect(solvedHtml).toContain('data-testid="camera-tracker-focal-mode"')
    expect(solvedHtml).toContain('data-testid="camera-tracker-btn-ground-plane"')
    expect(solvedHtml).toContain('data-testid="camera-tracker-btn-create-null"')
    expect(solvedHtml).toContain('data-testid="camera-tracker-btn-create-text"')
    expect(solvedHtml).toContain('data-testid="camera-tracker-btn-shadow-catcher"')
  })

  it('renders overlay canvas and 4-item ground-plane context menu', () => {
    const store = useCameraTrackerStore.getState()
    store.startSession('clip-1')
    store.setSolve(makeSampleSolve())
    store.setSelectedPointIds([1, 2, 3])
    store.setContextMenu({ x: 120, y: 140 })

    const html = renderToStaticMarkup(
      <CameraTrackerOverlay
        coordParams={{
          containerRect: {
            left: 0,
            top: 0,
            right: 960,
            bottom: 540,
            width: 960,
            height: 540,
            x: 0,
            y: 0,
            toJSON: () => ({}),
          } as DOMRect,
          playerSize: { width: 960, height: 540 },
          projectSize: { width: 1920, height: 1080 },
          zoom: 1,
        }}
        playerSize={{ width: 960, height: 540 }}
        currentFrame={0}
      />,
    )
    expect(html).toContain('data-testid="camera-tracker-viewport-overlay"')
    expect(html).toContain('data-testid="camera-tracker-context-menu"')
    expect(html).toContain('data-testid="camera-tracker-action-set-ground-plane"')
    expect(html).toContain('data-testid="camera-tracker-action-create-null"')
    expect(html).toContain('data-testid="camera-tracker-action-create-text"')
    expect(html).toContain('data-testid="camera-tracker-action-create-shadow-catcher"')
  })

  it('ships complete, identical camera-tracker.json translations across all 10 locales', () => {
    const expectedLocales = ['de', 'en', 'es', 'fr', 'it', 'ja', 'ko', 'pt-BR', 'tr', 'zh']
    const byLocale = new Map<string, Record<string, unknown>>()
    for (const [path, mod] of Object.entries(cameraTrackerLocaleModules)) {
      const match = path.match(/partials\/([^/]+)\/camera-tracker\.json$/)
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
