import { beforeEach, describe, expect, it, vi } from 'vitest'
import { useGizmoStore } from './gizmo-store'
import {
  attachWindowTransformInteraction,
  suppressPendingReleaseClick,
  suppressReleaseClick,
} from '../utils/gizmo-transform-interaction'

describe('useGizmoStore edge and free resize deformation', () => {
  beforeEach(() => {
    useGizmoStore.getState().setCanvasSize(1080, 1920)
    useGizmoStore.getState().setSnappingEnabled(false)
    useGizmoStore.getState().cancelInteraction()
  })

  const baseTransform = {
    x: 0,
    y: 0,
    width: 400,
    height: 200,
    rotation: 0,
    opacity: 1,
    cornerRadius: 0,
  }

  it('does not snap the untouched position axis onto a nearby guide', () => {
    const store = useGizmoStore.getState()
    store.setSnappingEnabled(true)
    store.startTranslate('clip', { x: 540, y: 960 }, { ...baseTransform, y: 1.75 })
    store.updateInteraction({ x: 560, y: 960 }, false)
    expect(store.endInteraction()).toMatchObject({ x: 20, y: 1.75 })
  })

  it('keeps an offset pivot fixed when snapping the resized edge', () => {
    const store = useGizmoStore.getState()
    store.setSnappingEnabled(true)
    const start = { ...baseTransform, anchorX: 100, height: 200.25 }
    store.startScale('clip', 'e', { x: 740, y: 960 }, start, 'video')
    store.updateInteraction({ x: 774, y: 960 }, false)
    const next = store.endInteraction()!
    expect(next.x + next.anchorX! - next.width / 2).toBeCloseTo(-100)
    expect(next.height).toBe(200.25)
    expect(next.x + next.width / 2).toBeCloseTo(270)
  })

  it('does not replace local width by rotated screen bounds when an edge aligns', () => {
    const store = useGizmoStore.getState()
    store.setSnappingEnabled(true)
    const start = { ...baseTransform, height: 540, rotation: 90 }
    store.startScale('clip', 'e', { x: 540, y: 1160 }, start, 'video')
    store.updateInteraction({ x: 540, y: 1260 }, false)
    expect(store.endInteraction()).toMatchObject({ width: 600, height: 540 })
  })

  it('keeps the mirrored image stationary when dragging the pivot', () => {
    const store = useGizmoStore.getState()
    const start = { ...baseTransform, flipHorizontal: true }
    store.startAnchor('clip', { x: 540, y: 960 }, start)
    store.updateInteraction({ x: 550, y: 960 }, false)
    expect(store.endInteraction()).toMatchObject({ x: 20, anchorX: 190 })
  })

  it('moves a rotated pivot in world space without snapping or restoring over a newer drag', () => {
    const store = useGizmoStore.getState()
    store.setSnappingEnabled(true)
    const start = { ...baseTransform, rotation: 90, anchorX: 100, anchorY: 75 }
    const interaction = store.startAnchor('clip', { x: 440, y: 935 }, start)
    store.updateInteraction({ x: 440, y: 940.25 }, false)
    const pivot = store.endInteraction()!
    expect(pivot.anchorX).toBeCloseTo(105.25)
    expect(pivot.anchorY).toBeCloseTo(75)
    expect(pivot.x).toBeCloseTo(-5.25)
    expect(pivot.y).toBeCloseTo(5.25)
    expect(useGizmoStore.getState().preview?.clip).toBeUndefined()
    store.startTranslate('clip', { x: 0, y: 0 }, pivot)
    store.updateInteraction({ x: 100, y: 100 }, false)
    const moved = store.endInteraction()
    store.clearInteraction(interaction)
    expect(store.endInteraction()).toBe(moved)
  })

  it('keeps animated subpixel values on the untouched axes and on click without drag', () => {
    const store = useGizmoStore.getState()
    const start = { ...baseTransform, width: 400.25, height: 200.5, x: 8.25, y: 1.75, rotation: 725 }
    const point = { x: 740, y: 960 }
    store.startTranslate('clip', point, start)
    store.updateInteraction(point, false)
    expect(store.endInteraction()).toEqual(start)
    store.updateInteraction({ x: 750, y: 960 }, false)
    expect(store.endInteraction()).toMatchObject({ y: 1.75, width: 400.25, height: 200.5 })
    store.setSnappingEnabled(true)
    store.startRotate('clip', point, start)
    store.updateInteraction(point, false)
    expect(store.endInteraction()).toEqual(start)
  })

  it.each([true, false])('keeps all turns when the drag crosses 180° (snap=%s)', (snap) => {
    const store = useGizmoStore.getState()
    store.setSnappingEnabled(snap)
    const start = { ...baseTransform, rotation: 540 }
    store.startRotate('clip', { x: 740, y: 960 }, start)
    for (const [x, y] of [[540, 1160], [340, 960], [540, 760], [740, 960], [540, 1160]] as const) {
      store.updateInteraction({ x, y }, false)
    }
    expect(store.endInteraction()?.rotation).toBeCloseTo(990)
  })

  it('deforms freely along one axis on edge handles without Shift and locks with Shift', () => {
    useGizmoStore.getState().startScale('clip-1', 'e', { x: 740, y: 960 }, baseTransform, 'video')
    useGizmoStore.getState().updateInteraction({ x: 840, y: 960 }, false)
    const edgeFree = useGizmoStore.getState().previewTransform!
    expect(edgeFree.width).toBe(600)
    expect(edgeFree.height).toBe(200)
    expect(edgeFree.aspectRatioLocked).toBe(false)

    useGizmoStore.getState().updateInteraction({ x: 840, y: 960 }, true)
    const edgeLocked = useGizmoStore.getState().previewTransform!
    expect(edgeLocked.width).toBe(600)
    expect(edgeLocked.height).toBe(300)
    expect(edgeLocked.aspectRatioLocked).toBeUndefined()
  })

  it('scales proportionally on corner handles without Shift and stretches freely when Shift is held', () => {
    useGizmoStore.getState().startScale('clip-1', 'se', { x: 740, y: 1060 }, baseTransform, 'video')
    useGizmoStore.getState().updateInteraction({ x: 840, y: 1260 }, false)
    const cornerLocked = useGizmoStore.getState().previewTransform!
    expect(Math.round(cornerLocked.width / cornerLocked.height)).toBe(2)
    expect(cornerLocked.aspectRatioLocked).toBeUndefined()

    useGizmoStore.getState().updateInteraction({ x: 840, y: 1260 }, true)
    const cornerFree = useGizmoStore.getState().previewTransform!
    expect(cornerFree.width).toBe(600)
    expect(cornerFree.height).toBe(600)
    expect(cornerFree.aspectRatioLocked).toBe(false)
  })

  it('suppresses the post-drag release click deterministically on normal finish and Esc cancel', () => {
    const origWindow = globalThis.window
    const origDocument = globalThis.document
    const listeners = new Map<string, Set<EventListener>>()
    const fakeWindow = {
      addEventListener: (type: string, fn: EventListener, capture?: boolean) => {
        const key = `${type}:${capture ? 'c' : 'b'}`
        if (!listeners.has(key)) listeners.set(key, new Set())
        listeners.get(key)!.add(fn)
      },
      removeEventListener: (type: string, fn: EventListener, capture?: boolean) => {
        listeners.get(`${type}:${capture ? 'c' : 'b'}`)?.delete(fn)
      },
      setTimeout: globalThis.setTimeout.bind(globalThis),
      clearTimeout: globalThis.clearTimeout.bind(globalThis),
    }
    const dispatch = (type: string) => {
      let stopped = false
      const event = {
        type,
        clientX: 100,
        clientY: 100,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        preventDefault: vi.fn(),
        stopPropagation: vi.fn(() => {
          stopped = true
        }),
        stopImmediatePropagation: vi.fn(() => {
          stopped = true
        }),
      }
      for (const fn of [...(listeners.get(`${type}:c`) ?? [])]) {
        fn(event as unknown as Event)
      }
      if (!stopped) {
        for (const fn of [...(listeners.get(`${type}:b`) ?? [])]) {
          fn(event as unknown as Event)
        }
      }
      return { event, stopped }
    }

    vi.useFakeTimers()
    ;(globalThis as unknown as { window: unknown }).window = fakeWindow
    ;(globalThis as unknown as { document: unknown }).document = { body: { style: { cursor: '' } } }
    try {
      const bgClick = vi.fn()
      fakeWindow.addEventListener('click', bgClick, false)

      const cancel = attachWindowTransformInteraction({
        toCanvasPoint: () => ({ x: 100, y: 100 }),
        updateInteraction: vi.fn(),
        startTransform: baseTransform,
        endInteraction: () => ({ ...baseTransform, x: 50 }),
        onTransformEnd: vi.fn(),
        operation: 'move',
      })

      cancel({ suppressNextRelease: true })
      vi.advanceTimersByTime(500)
      dispatch('mouseup')
      const cancelledClick = dispatch('click')
      expect(cancelledClick.stopped).toBe(true)
      expect(bgClick).not.toHaveBeenCalled()

      vi.advanceTimersByTime(10)
      const normalBgClick = dispatch('click')
      expect(normalBgClick.stopped).toBe(false)
      expect(bgClick).toHaveBeenCalledTimes(1)

      suppressPendingReleaseClick()
      dispatch('mousedown')
      dispatch('mouseup')
      const freshClick = dispatch('click')
      expect(freshClick.stopped).toBe(false)
      expect(bgClick).toHaveBeenCalledTimes(2)

      suppressReleaseClick()
      const immediateClick = dispatch('click')
      expect(immediateClick.stopped).toBe(true)
      expect(bgClick).toHaveBeenCalledTimes(2)
    } finally {
      vi.useRealTimers()
      ;(globalThis as unknown as { window: unknown }).window = origWindow
      ;(globalThis as unknown as { document: unknown }).document = origDocument
    }
  })
})
