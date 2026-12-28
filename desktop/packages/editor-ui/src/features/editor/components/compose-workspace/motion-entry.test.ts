import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/features/editor/deps/timeline-motion', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/timeline-motion')>()
  const liveHook = <T extends { getState: () => unknown }>(store: T) =>
    Object.assign(
      (selector?: (state: ReturnType<T['getState']>) => unknown) =>
        selector ? selector(store.getState() as ReturnType<T['getState']>) : store.getState(),
      store,
    )
  return {
    ...actual,
    useCompositionNavigationStore: liveHook(actual.useCompositionNavigationStore),
    useCompositionsStore: liveHook(actual.useCompositionsStore),
    useItemsStore: liveHook(actual.useItemsStore),
  }
})

import { motionCompositionToOpen } from './motion-entry'
import {
  LAYER_COLUMN_WIDTH,
  MIN_MOTION_LAYER_COLUMN_WIDTH,
  MIN_MOTION_TIMELINE_WIDTH,
  resolveMotionLayerColumns,
} from './motion-timeline-primitives'
import {
  createMotionTimeViewportController,
  type MotionTimeViewport,
} from './motion-time-viewport-controller'
import { CompositingTimeline } from './compositing-timeline'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { makeTimelineTrack, resetTimelineCompositionTestState } from '@/features/timeline/test-helpers'

const entry = {
  motionIds: ['first', 'title', 'last'],
  activeCompositionId: null,
  items: [
    { id: 'clip', compositionId: 'title' },
    { id: 'cut', compositionId: 'sequence' },
  ],
  selectedItemIds: [] as string[],
  lastOpenedCompositionId: 'last',
}

describe('motionCompositionToOpen', () => {
  it('stays in the composition the person is editing', () => {
    expect(
      motionCompositionToOpen({ ...entry, activeCompositionId: 'title', selectedItemIds: ['cut'] }),
    ).toBe('title')
  })

  it('opens the composition of the selected clip', () => {
    expect(motionCompositionToOpen({ ...entry, selectedItemIds: ['cut', 'clip'] })).toBe('title')
  })

  it('falls back to the last one opened, then to the first', () => {
    expect(motionCompositionToOpen({ ...entry, selectedItemIds: ['cut'] })).toBe('last')
    expect(motionCompositionToOpen({ ...entry, lastOpenedCompositionId: 'deleted' })).toBe('first')
    expect(motionCompositionToOpen({ ...entry, motionIds: [] })).toBeUndefined()
  })
})

describe('resolveMotionLayerColumns responsive layout at 1280x720 and 150% DPI', () => {
  it('keeps at least 360px of usable timeline width at 1280x720 with both sidebars full-column', () => {
    // At 1280px wide with ~300px left + ~300px right sidebars, center timeline container is ~680px.
    const layout = resolveMotionLayerColumns(680, null)
    const usableTimelineWidth = 680 - layout.totalWidth
    expect(usableTimelineWidth).toBeGreaterThanOrEqual(MIN_MOTION_TIMELINE_WIDTH)
    expect(layout.totalWidth).toBeGreaterThanOrEqual(MIN_MOTION_LAYER_COLUMN_WIDTH)
    expect(layout.showMode).toBe(false)
    expect(layout.showTiming).toBe(false)
    expect(layout.showParent).toBe(false)
  })

  it('provides a minimum horizontal scroll content width when the viewport is narrower than 580px (150% DPI)', () => {
    const layout = resolveMotionLayerColumns(500, null)
    expect(layout.totalWidth).toBe(MIN_MOTION_LAYER_COLUMN_WIDTH)
    expect(layout.minScrollContentWidth).toBe(
      MIN_MOTION_LAYER_COLUMN_WIDTH + MIN_MOTION_TIMELINE_WIDTH,
    )
    expect(layout.minScrollContentWidth - layout.totalWidth).toBe(MIN_MOTION_TIMELINE_WIDTH)
  })

  it('keeps all Motion columns visible on wide desktop viewports and clamps user resize cleanly', () => {
    const wide = resolveMotionLayerColumns(1400, null)
    expect(wide.totalWidth).toBe(LAYER_COLUMN_WIDTH)
    expect(wide.showParent).toBe(true)
    expect(wide.showTiming).toBe(true)
    expect(wide.showMode).toBe(true)

    const userShrunk = resolveMotionLayerColumns(1400, 380)
    expect(userShrunk.totalWidth).toBe(380)
    expect(userShrunk.showParent).toBe(true)
    expect(userShrunk.showTiming).toBe(false)
    expect(userShrunk.showMode).toBe(false)

    const userOverwide = resolveMotionLayerColumns(900, 800)
    expect(900 - userOverwide.totalWidth).toBeGreaterThanOrEqual(MIN_MOTION_TIMELINE_WIDTH)
  })
})

function makeFakeWheelTarget() {
  let listener: ((event: WheelEvent) => void) | null = null
  const root = {
    addEventListener: (_type: string, fn: (event: WheelEvent) => void) => {
      listener = fn
    },
    removeEventListener: () => {
      listener = null
    },
  } as unknown as HTMLElement
  return {
    root,
    dispatchWheel: (init: Partial<WheelEvent>) => {
      const event = {
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        deltaX: 0,
        deltaY: 0,
        clientX: 0,
        preventDefault: vi.fn(),
        stopPropagation: vi.fn(),
        ...init,
      } as unknown as WheelEvent
      listener?.(event)
      return event
    },
  }
}

describe('Motion playhead, scroll container, and wheel viewport alignment below 580px', () => {
  afterEach(() => {
    vi.useRealTimers()
    resetTimelineCompositionTestState()
  })

  it('aligns Ctrl+wheel zoom pivot and horizontal pan to the 360px scrolled ruler width below 580px', () => {
    vi.useFakeTimers()
    const origWindow = globalThis.window
    const origRaf = globalThis.requestAnimationFrame
    const origCaf = globalThis.cancelAnimationFrame
    try {
      Object.defineProperty(globalThis, 'window', {
        configurable: true,
        writable: true,
        value: { setTimeout: globalThis.setTimeout, clearTimeout: globalThis.clearTimeout },
      })
      globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => {
        cb(0)
        return 1
      }) as typeof requestAnimationFrame
      globalThis.cancelAnimationFrame = vi.fn()

      const layout = resolveMotionLayerColumns(500, null)
      expect(layout.totalWidth).toBe(220)
      expect(layout.minScrollContentWidth).toBe(580)

      let viewport: MotionTimeViewport = { startFrame: 0, endFrame: 100 }
      let scrollLeft = 0
      const scrollRect = { left: 100, right: 600, width: 500 } as DOMRect
      const rulerSurface = {
        getBoundingClientRect: () =>
          ({
            left: scrollRect.left + layout.totalWidth - scrollLeft,
            right: scrollRect.left + layout.totalWidth - scrollLeft + MIN_MOTION_TIMELINE_WIDTH,
            width: MIN_MOTION_TIMELINE_WIDTH,
          }) as DOMRect,
      } as unknown as HTMLElement
      const scrollArea = {
        clientWidth: 500,
        scrollWidth: 580,
        get scrollLeft() {
          return scrollLeft
        },
        scrollTop: 0,
        getBoundingClientRect: () => scrollRect,
        querySelector: () => rulerSurface,
      } as unknown as HTMLElement

      const committed: MotionTimeViewport[] = []
      const controller = createMotionTimeViewportController({
        layerColumnWidth: LAYER_COLUMN_WIDTH,
        getLayerColumnWidth: () => layout.totalWidth,
        getDurationInFrames: () => 200,
        getTimeViewport: () => viewport,
        preparePreview: vi.fn(),
        previewViewport: vi.fn(),
        commitViewport: (next) => {
          viewport = next
          committed.push(next)
        },
        getScrollArea: () => scrollArea,
        getRulerSurface: () => rulerSurface,
      })

      const target = makeFakeWheelTarget()
      const detach = controller.attach(target.root)

      // At scrollLeft=0, ruler starts at x=320 and spans 360px -> midpoint is x=500.
      // Zooming in by 0.8 around midpoint (pivotRatio=0.5) must yield [10, 90], not [13, 93].
      target.dispatchWheel({ ctrlKey: true, deltaY: -100, clientX: 500 })
      vi.advanceTimersByTime(150)
      expect(committed.at(-1)).toEqual({ startFrame: 10, endFrame: 90 })

      // Scroll horizontally by 80px: ruler now starts at x=240 (100+220-80), midpoint is x=420.
      viewport = { startFrame: 0, endFrame: 100 }
      scrollLeft = 80
      target.dispatchWheel({ ctrlKey: true, deltaY: -100, clientX: 420 })
      vi.advanceTimersByTime(150)
      expect(committed.at(-1)).toEqual({ startFrame: 10, endFrame: 90 })

      // Pointer at x=250 is now inside the scrolled timeline pane (250 >= 240), not the layer column.
      viewport = { startFrame: 0, endFrame: 100 }
      target.dispatchWheel({ deltaX: 90, clientX: 250 })
      vi.advanceTimersByTime(150)
      // 90px / 360px * 100 frames = 25 frames pan (would be ~32.14 frames if using clientWidth - 220 = 280px).
      expect(committed.at(-1)).toEqual({ startFrame: 25, endFrame: 125 })

      // Pointer at x=200 is still inside the visible layer column (< 240) and must not pan.
      const beforeLayerWheel = committed.length
      target.dispatchWheel({ deltaX: 90, clientX: 200 })
      vi.advanceTimersByTime(150)
      expect(committed.length).toBe(beforeLayerWheel)

      detach()

      // Also verify fallback path without an explicit ruler surface uses scrollWidth + scrollLeft.
      const fallbackScrollArea = {
        clientWidth: 500,
        scrollWidth: 580,
        get scrollLeft() {
          return scrollLeft
        },
        scrollTop: 0,
        getBoundingClientRect: () => scrollRect,
        querySelector: () => null,
      } as unknown as HTMLElement
      viewport = { startFrame: 0, endFrame: 100 }
      scrollLeft = 80
      const fallbackController = createMotionTimeViewportController({
        layerColumnWidth: LAYER_COLUMN_WIDTH,
        getLayerColumnWidth: () => layout.totalWidth,
        getDurationInFrames: () => 200,
        getTimeViewport: () => viewport,
        preparePreview: vi.fn(),
        previewViewport: vi.fn(),
        commitViewport: (next) => {
          viewport = next
          committed.push(next)
        },
        getScrollArea: () => fallbackScrollArea,
      })
      const fallbackTarget = makeFakeWheelTarget()
      const detachFallback = fallbackController.attach(fallbackTarget.root)
      fallbackTarget.dispatchWheel({ ctrlKey: true, deltaY: -100, clientX: 420 })
      vi.advanceTimersByTime(150)
      expect(committed.at(-1)).toEqual({ startFrame: 10, endFrame: 90 })
      detachFallback()
    } finally {
      Object.defineProperty(globalThis, 'window', {
        configurable: true,
        writable: true,
        value: origWindow,
      })
      globalThis.requestAnimationFrame = origRaf
      globalThis.cancelAnimationFrame = origCaf
    }
  })

  it('renders motion-playhead-overlay and MotionActiveRegionOverlay inside the minScrollContentWidth scroll container', () => {
    resetTimelineCompositionTestState()
    const comp = {
      id: 'comp-narrow',
      name: 'Narrow Comp',
      editorKind: 'composite-2d' as const,
      tracks: [makeTimelineTrack({ id: 't1', name: 'Layer 1', order: 0 })],
      items: [],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 120,
    }
    useCompositionsStore.getState().setCompositions([comp])
    useItemsStore.getState().setTracks(comp.tracks)
    useItemsStore.getState().setItems([])
    useCompositionNavigationStore.setState({
      activeCompositionId: comp.id,
      breadcrumbs: [{ compositionId: comp.id, label: comp.name }],
    })

    const html = renderToStaticMarkup(createElement(CompositingTimeline))
    const scrollAreaIdx = html.indexOf('data-testid="motion-layer-scroll-area"')
    const playheadOverlayIdx = html.indexOf('data-testid="motion-playhead-overlay"')
    const activeRegionIdx = html.indexOf('data-testid="motion-active-region-overlay"')
    const rulerIdx = html.indexOf('data-testid="motion-ruler-viewport"')

    expect(scrollAreaIdx).toBeGreaterThan(-1)
    expect(playheadOverlayIdx).toBeGreaterThan(scrollAreaIdx)
    expect(activeRegionIdx).toBeGreaterThan(playheadOverlayIdx)
    expect(rulerIdx).toBeGreaterThan(playheadOverlayIdx)
    // Verify the scroll content container carrying min-width wraps both playhead overlay and ruler.
    const betweenScrollAndPlayhead = html.slice(scrollAreaIdx, playheadOverlayIdx)
    expect(betweenScrollAndPlayhead).toMatch(/min-width:\d+px/)
  })
})
