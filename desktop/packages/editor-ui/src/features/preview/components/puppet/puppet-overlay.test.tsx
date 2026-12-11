import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import {
  PUPPET_OVERLAY_PADDING,
  PuppetOverlay,
  WarpInspector,
  canvasToProject,
  createIdentityBezierWarp,
  createIdentityMeshWarpGrid,
  extractWireframeEdges,
  hitTestBezierHandle,
  hitTestPuppetPin,
  projectToCanvas,
  usePuppetWarpStore,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, params?: Record<string, unknown>) =>
    params ? `${key}:${JSON.stringify(params)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

vi.mock('./puppet-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./puppet-store')>()
  const store = actual.usePuppetWarpStore
  const useLiveStore = Object.assign(
    <T,>(selector: (state: ReturnType<typeof store.getState>) => T) => selector(store.getState()),
    store,
  )
  return { ...actual, usePuppetWarpStore: useLiveStore }
})

const puppetLocaleModules = import.meta.glob<{ default: Record<string, unknown> }>(
  '../../../../i18n/locales/partials/*/puppet.json',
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

describe('puppet-geometry', () => {
  it('round-trips project and canvas coordinates cleanly', () => {
    const pt: [number, number] = [640.5, 360.25]
    const canvas = projectToCanvas(pt, 0.5, PUPPET_OVERLAY_PADDING)
    const back = canvasToProject(canvas, 0.5, PUPPET_OVERLAY_PADDING)
    expect(back[0]).toBeCloseTo(pt[0], 6)
    expect(back[1]).toBeCloseTo(pt[1], 6)
  })

  it('hit-tests puppet pins and bezier handles accurately', () => {
    const store = usePuppetWarpStore.getState()
    store.stopSession()
    const p1 = store.addPin([200, 150], 'position')
    const p2 = store.addPin([400, 250], 'overlap')
    const scale = 1
    const c1 = projectToCanvas(p1.targetPos, scale)
    const c2 = projectToCanvas(p2.restPos, scale)
    expect(hitTestPuppetPin(c1[0], c1[1], [p1, p2], scale)).toBe(p1.id)
    expect(hitTestPuppetPin(c2[0] + 4, c2[1] - 3, [p1, p2], scale)).toBe(p2.id)
    expect(hitTestPuppetPin(c2[0] + 50, c2[1], [p1, p2], scale)).toBeNull()

    const bez = createIdentityBezierWarp()
    const tlCanvas = projectToCanvas([0, 0], scale)
    expect(hitTestBezierHandle(tlCanvas[0], tlCanvas[1], bez, { width: 1000, height: 500 }, scale)).toBe('topLeft')
  })

  it('deduplicates interior wireframe edges for mesh preview', () => {
    const edges = extractWireframeEdges({
      vertices: [
        [0, 0],
        [100, 0],
        [100, 100],
        [0, 100],
      ],
      triangles: [
        [0, 1, 2],
        [0, 2, 3],
      ],
    })
    expect(edges).toHaveLength(5)
  })

  it('builds exact identity Mesh Warp and Bezier Warp defaults', () => {
    const grid = createIdentityMeshWarpGrid(3, 4)
    expect(grid.rows).toBe(3)
    expect(grid.cols).toBe(4)
    expect(grid.points).toHaveLength(20)
    expect(grid.points[0]?.position).toEqual([0, 0])
    expect(grid.points[19]?.position).toEqual([1, 1])

    const bez = createIdentityBezierWarp()
    expect(bez.topLeft).toEqual([0, 0])
    expect(bez.bottomRight).toEqual([1, 1])
    expect(bez.topTangentLeft[0]).toBeCloseTo(1 / 3, 6)
  })
})

describe('puppet-store & WarpInspector / PuppetOverlay rendering', () => {
  beforeEach(() => {
    const s = usePuppetWarpStore.getState()
    s.stopSession()
    for (const pin of [...s.pins]) {
      s.removePin(pin.id)
    }
    s.resetMeshWarp()
    s.resetBezierWarp()
    s.reconstructLiquify()
  })

  it('manages all four pin kinds, mesh warp grid, bezier handles, and liquify strokes', () => {
    const s = usePuppetWarpStore.getState()
    s.startSession('layer-1', 'puppet')
    const pPos = s.addPin([100, 100], 'position')
    const pBend = s.addPin([200, 100], 'bend')
    const pStarch = s.addPin([150, 150], 'starch')
    const pOverlap = s.addPin([220, 120], 'overlap')
    expect(usePuppetWarpStore.getState().pins).toHaveLength(4)

    s.movePin(pPos.id, [140, 180])
    expect(usePuppetWarpStore.getState().pins.find((p) => p.id === pPos.id)?.targetPos).toEqual([140, 180])
    s.updatePin(pBend.id, { rotationDeg: 30, scale: 1.2 })
    s.updatePin(pStarch.id, { starchAmount: 8 })
    s.updatePin(pOverlap.id, { overlapDepth: 15 })
    s.resetPins()
    expect(usePuppetWarpStore.getState().pins.find((p) => p.id === pPos.id)?.targetPos).toEqual([100, 100])
    expect(usePuppetWarpStore.getState().pins.find((p) => p.id === pBend.id)?.rotationDeg).toBe(0)

    s.setMeshWarpSize(6, 5)
    expect(usePuppetWarpStore.getState().meshWarpGrid.rows).toBe(6)
    expect(usePuppetWarpStore.getState().meshWarpGrid.cols).toBe(5)

    s.setBezierHandle('topLeft', [0.1, 0.2])
    expect(usePuppetWarpStore.getState().bezierWarp.topLeft).toEqual([0.1, 0.2])
    s.resetBezierWarp()
    expect(usePuppetWarpStore.getState().bezierWarp.topLeft).toEqual([0, 0])

    s.setLiquifyBrush('twirl-cw')
    s.setLiquifySettings({ radius: 0.2, pressure: 0.8 })
    s.addLiquifyStroke([
      [0.3, 0.4],
      [0.5, 0.6],
    ])
    expect(usePuppetWarpStore.getState().liquifyStrokes).toHaveLength(1)
    s.reconstructLiquify()
    expect(usePuppetWarpStore.getState().liquifyStrokes).toHaveLength(0)
  })

  it('renders WarpInspector across all 4 tabs and PuppetOverlay canvas', () => {
    const s = usePuppetWarpStore.getState()
    s.startSession('layer-1', 'puppet')
    s.addPin([100, 120], 'overlap')

    const puppetHtml = renderToStaticMarkup(<WarpInspector />)
    expect(puppetHtml).toContain('data-testid="warp-section-puppet"')
    expect(puppetHtml).toContain('puppet.pinProps.inFront')

    s.setToolMode('mesh-warp')
    const meshHtml = renderToStaticMarkup(<WarpInspector />)
    expect(meshHtml).toContain('data-testid="warp-section-mesh-warp"')

    s.setToolMode('bezier-warp')
    const bezHtml = renderToStaticMarkup(<WarpInspector />)
    expect(bezHtml).toContain('data-testid="warp-section-bezier-warp"')

    s.setToolMode('liquify')
    const liqHtml = renderToStaticMarkup(<WarpInspector />)
    expect(liqHtml).toContain('data-testid="warp-section-liquify"')
    expect(liqHtml).toContain('data-testid="liquify-reconstruct-all"')

    const rect: DOMRect = {
      x: 0,
      y: 0,
      width: 960,
      height: 540,
      top: 0,
      left: 0,
      right: 960,
      bottom: 540,
      toJSON: () => ({}),
    }
    const overlayHtml = renderToStaticMarkup(
      <PuppetOverlay
        coordParams={{
          containerRect: rect,
          playerSize: { width: 960, height: 540 },
          projectSize: { width: 1920, height: 1080 },
          zoom: 1,
        }}
        playerSize={{ width: 960, height: 540 }}
      />,
    )
    expect(overlayHtml).toContain('data-testid="puppet-warp-overlay"')
  })
})

describe('puppet i18n locale parity', () => {
  it('ships identical puppet.json keys across all 10 locales', () => {
    const entries = Object.entries(puppetLocaleModules)
    expect(entries).toHaveLength(10)
    const enEntry = entries.find(([path]) => path.includes('/en/puppet.json'))
    expect(enEntry).toBeDefined()
    const expectedKeys = flattenKeys(enEntry![1].default)
    expect(expectedKeys.length).toBeGreaterThan(25)

    for (const [path, mod] of entries) {
      const keys = flattenKeys(mod.default)
      expect(keys, `locale ${path} must match en/puppet.json keys`).toEqual(expectedKeys)
    }
  })
})
