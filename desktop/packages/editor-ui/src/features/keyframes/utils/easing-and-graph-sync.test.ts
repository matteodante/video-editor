import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { TimelineTrack, VideoItem } from '@/types/timeline'
import type { VectorKeyframe } from '@/types/keyframe'
import { applyEasingConfig, cubicBezier, easeIn, easeOut } from '@/shared/utils/easing'
import { getBezierPresetForEasing } from './easing-presets'
import { handleGraphPaneKeyDown } from '../components/dopesheet-editor/dopesheet-graph-display'
import { interpolateVectorPropertyValue } from './vector-interpolation'
import {
  applyVectorBezierHandleMove,
  buildEditorKeyframesByProperty,
  getBezierEditorEasing,
} from '@/features/timeline/components/keyframe-graph-panel-model'
import { pasteVectorKeyframePayload } from '@/features/timeline/components/paste-keyframes'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { easeStoredKeyframes } from '@/features/timeline/stores/stored-keyframes'
import { getEditorVectorKeyframeId } from './vector-proxy'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'

function makeTrack(): TimelineTrack {
  return {
    id: 'track-v1',
    name: 'V1',
    kind: 'video',
    order: 0,
    height: 64,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    items: [],
  }
}

function makeVideo(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    id: 'vid-1',
    type: 'video',
    trackId: 'track-v1',
    from: 0,
    durationInFrames: 60,
    label: 'Clip',
    mediaId: 'm1',
    src: 'blob:video',
    transform: {
      x: 0,
      y: 0,
      width: 200,
      height: 100,
      anchorX: 30,
      anchorY: 42,
      rotation: 0,
      opacity: 1,
    },
    ...overrides,
  }
}

describe('UI-6 & KFRM-1/2 TS easing and keyframe graph editor sync', () => {
  beforeEach(() => {
    useTimelineSettingsStore.getState().setFps(30)
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([makeVideo()])
    useKeyframesStore.getState().setKeyframes([])
    useSessionStore.getState().clearHistory()
  })

  it('KFRM-2: cubicBezier converges monotonically via bisection fallback on steep AE 100% influence curves', () => {
    // AE 100% Easy Ease: (1, 0, 0, 1)
    const easyEase = { x1: 1, y1: 0, x2: 0, y2: 1 }
    let prev = -1
    for (let i = 0; i <= 200; i++) {
      const y = cubicBezier(i / 200, easyEase)
      expect(y).toBeGreaterThanOrEqual(prev - 1e-9)
      prev = y
    }
    expect(cubicBezier(0.4998, easyEase)).toBeCloseTo(0.4448, 3)

    // AE 100% Ease Out: (0, 1, 0, 1)
    expect(cubicBezier(0.0005, { x1: 0, y1: 1, x2: 0, y2: 1 })).toBeCloseTo(0.2197, 3)

    // AE 100% Ease In: (1, 0, 1, 0)
    expect(cubicBezier(0.9999, { x1: 1, y1: 0, x2: 1, y2: 0 })).toBeCloseTo(0.8671, 3)
  })

  it('KFRM-1: springEasing never returns NaN, settles smoothly when overdamped, and preserves bouncy overshoot > 1.2', () => {
    // NaN traps
    expect(
      Number.isFinite(
        applyEasingConfig(0.5, { type: 'spring', spring: { tension: 100, friction: 0, mass: 1 } }),
      ),
    ).toBe(true)
    expect(
      Number.isFinite(
        applyEasingConfig(0.5, { type: 'spring', spring: { tension: 100, friction: 20, mass: 0 } }),
      ),
    ).toBe(true)
    expect(
      Number.isFinite(
        applyEasingConfig(0.5, {
          type: 'spring',
          spring: { tension: 100, friction: 20 * (1 + 1e-15), mass: 1 },
        }),
      ),
    ).toBe(true)

    // Overdamped settling without final-frame teleport
    const overdamped2 = applyEasingConfig(0.999, {
      type: 'spring',
      spring: { tension: 100, friction: 40, mass: 1 },
    })
    const overdamped5 = applyEasingConfig(0.999, {
      type: 'spring',
      spring: { tension: 100, friction: 100, mass: 1 },
    })
    expect(Math.abs(overdamped2 - 1)).toBeLessThan(0.025)
    expect(Math.abs(overdamped5 - 1)).toBeLessThan(0.025)

    // Underdamped bouncy overshoot preserved above 1.2
    let peak = 0
    for (let i = 1; i < 100; i++) {
      peak = Math.max(
        peak,
        applyEasingConfig(i / 100, {
          type: 'spring',
          spring: { tension: 300, friction: 10, mass: 1 },
        }),
      )
    }
    expect(peak).toBeGreaterThan(1.3)
  })

  it('UI-6: easing presets match evaluated quadratic curves and getBezierEditorEasing unlocks both handles', () => {
    const easeInBezier = getBezierPresetForEasing('ease-in')!
    const easeOutBezier = getBezierPresetForEasing('ease-out')!

    for (const t of [0.1, 0.25, 0.5, 0.75, 0.9]) {
      expect(cubicBezier(t, easeInBezier)).toBeCloseTo(easeIn(t), 5)
      expect(cubicBezier(t, easeOutBezier)).toBeCloseTo(easeOut(t), 5)
    }

    expect(getBezierEditorEasing('ease-in')).toBe('cubic-bezier')
    expect(getBezierEditorEasing('ease-out')).toBe('cubic-bezier')
    expect(getBezierEditorEasing('ease-in-out')).toBe('cubic-bezier')
  })

  it('UI-6: Value Graph projects temporalEase timing to match interpolateVectorPropertyValue', () => {
    const item = makeVideo()
    const vecKeyframes: VectorKeyframe[] = [
      {
        id: 'vk-0',
        frame: 0,
        value: { x: 0, y: 0 },
        easing: 'linear',
        temporalEase: { out: { speed: 0, influence: 80 } },
      },
      {
        id: 'vk-30',
        frame: 30,
        value: { x: 300, y: 0 },
        easing: 'linear',
        temporalEase: { in: { speed: 0, influence: 80 } },
      },
    ]
    const itemKeyframes = {
      itemId: item.id,
      properties: [],
      vectorProperties: [{ property: 'position' as const, keyframes: vecKeyframes }],
    }

    const projected = buildEditorKeyframesByProperty({
      properties: ['x', 'y'],
      owner: item,
      itemKeyframes,
      canvas: { width: 1920, height: 1080, fps: 30 },
      trimToItemBounds: true,
    })

    const graphStartKf = projected.x?.[0]!
    expect(graphStartKf.easingConfig?.type).toBe('cubic-bezier')

    // Curve drawn by GraphCurve at t = 0.25 must match interpolateVectorPropertyValue at frame 7.5
    const graphEased = applyEasingConfig(0.25, graphStartKf.easingConfig!)
    const engineValue = interpolateVectorPropertyValue(
      'position',
      vecKeyframes,
      7.5,
      { x: 0, y: 0 },
      30,
    )
    expect(graphEased * 300).toBeCloseTo(engineValue.x, 3)
  })

  it('UI-6: pasteVectorKeyframePayload preserves unpasted anchor axis instead of overwriting with scale %', () => {
    const item = makeVideo()
    const baseTransform = {
      x: 0,
      y: 0,
      width: 200,
      height: 100,
      anchorX: 30,
      anchorY: 42,
      rotation: 0,
      opacity: 1,
      cornerRadius: 0,
    }
    const existingItemKeyframes = {
      itemId: item.id,
      properties: [],
      vectorProperties: [
        {
          property: 'anchor' as const,
          keyframes: [
            { id: 'ak-0', frame: 0, value: { x: 30, y: 42 }, easing: 'linear' as const },
          ],
        },
      ],
    }
    useKeyframesStore.getState().setKeyframes([existingItemKeyframes])

    const pasted = pasteVectorKeyframePayload({
      item,
      baseTransform,
      canvas: { width: 1920, height: 1080, fps: 30 },
      getItem: (id) => useItemsStore.getState().itemById[id],
      getKeyframes: (id) => useKeyframesStore.getState().keyframesByItemId[id],
      payload: {
        property: 'anchorX',
        vectorProperty: 'anchor',
        axis: 'x',
        frame: 10,
        value: 75,
        easing: 'linear',
      },
    })

    expect(pasted).not.toBeNull()
    const storedAnchorKfs = useKeyframesStore
      .getState()
      .getVectorKeyframesForProperty('vid-1', 'anchor')
    const pastedKf = storedAnchorKfs.find((k) => k.frame === 10)
    expect(pastedKf?.value).toEqual({ x: 75, y: 42 })
  })

  it('UI-6: applyVectorBezierHandleMove clears segment temporalEase so interpolateVectorPropertyValue matches the dragged Bezier', () => {
    const startKf: VectorKeyframe = {
      id: 'vk-0',
      frame: 0,
      value: { x: 0, y: 0 },
      easing: 'ease-in',
      temporalEase: {
        in: { speed: 10, influence: 40 },
        out: { speed: 0, influence: 90 },
      },
    }
    const endKf: VectorKeyframe = {
      id: 'vk-30',
      frame: 30,
      value: { x: 300, y: 0 },
      easing: 'linear',
      temporalEase: {
        in: { speed: 0, influence: 90 },
        out: { speed: 20, influence: 50 },
      },
    }
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'vid-1',
        properties: [],
        vectorProperties: [{ property: 'position', keyframes: [startKf, endKf] }],
      },
    ])

    const customBezier = { x1: 0.1, y1: 0.9, x2: 0.2, y2: 1.0 }
    applyVectorBezierHandleMove({
      itemId: 'vid-1',
      property: 'position',
      keyframe: startKf,
      bezier: customBezier,
    })

    const updated = useKeyframesStore.getState().getVectorKeyframesForProperty('vid-1', 'position')
    expect(updated[0]!.easing).toBe('cubic-bezier')
    expect(updated[0]!.temporalEase).toEqual({ in: { speed: 10, influence: 40 } })
    expect(updated[1]!.temporalEase).toEqual({ out: { speed: 20, influence: 50 } })

    const evaluated = interpolateVectorPropertyValue('position', updated, 7.5, { x: 0, y: 0 }, 30)
    expect(evaluated.x).toBeCloseTo(cubicBezier(0.25, customBezier) * 300, 3)
  })

  it('easeStoredKeyframes clears segment temporalEase handles across multiple consecutive vector keys', () => {
    const k0: VectorKeyframe = {
      id: 'vk-0',
      frame: 0,
      value: { x: 0, y: 0 },
      easing: 'linear',
      temporalEase: { in: { speed: 5, influence: 30 }, out: { speed: 10, influence: 80 } },
    }
    const k1: VectorKeyframe = {
      id: 'vk-1',
      frame: 30,
      value: { x: 200, y: 0 },
      easing: 'linear',
      temporalEase: { in: { speed: 15, influence: 70 }, out: { speed: 20, influence: 60 } },
    }
    const k2: VectorKeyframe = {
      id: 'vk-2',
      frame: 60,
      value: { x: 400, y: 0 },
      easing: 'linear',
      temporalEase: { in: { speed: 25, influence: 50 }, out: { speed: 30, influence: 40 } },
    }
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'vid-1',
        properties: [],
        vectorProperties: [{ property: 'position', keyframes: [k0, k1, k2] }],
      },
    ])

    easeStoredKeyframes(
      [
        { itemId: 'vid-1', property: 'x', keyframeId: getEditorVectorKeyframeId('vk-0', 'x') },
        { itemId: 'vid-1', property: 'x', keyframeId: getEditorVectorKeyframeId('vk-1', 'x') },
      ],
      'ease-in-out',
    )

    const after = useKeyframesStore.getState().getVectorKeyframesForProperty('vid-1', 'position')
    // k0 keeps its incoming handle (previous segment), clears out.
    expect(after[0]!.easing).toBe('ease-in-out')
    expect(after[0]!.temporalEase).toEqual({ in: { speed: 5, influence: 30 } })
    // k1 had in cleared by easing k0 and out cleared by easing k1 -> both handles cleared (fresh state read!).
    expect(after[1]!.easing).toBe('ease-in-out')
    expect(after[1]!.temporalEase).toBeUndefined()
    // k2 had in cleared by easing k1, keeps its outgoing handle (next segment).
    expect(after[2]!.temporalEase).toEqual({ out: { speed: 30, influence: 40 } })
  })

  it('leaves Delete and the arrows to a field inside the graph pane', () => {
    const press = (key: string, inField: boolean) => {
      const options = {
        disabled: false,
        propertyLocked: false,
        selectedRefs: [{ itemId: 'vid-1', property: 'x' as const, keyframeId: 'k1' }],
        onRemoveKeyframes: vi.fn(),
        onNudge: vi.fn(),
      }
      const target = { closest: () => (inField ? {} : null) }
      const event = { target, key, shiftKey: false, ctrlKey: false, metaKey: false, altKey: false }
      handleGraphPaneKeyDown({ ...event, preventDefault: vi.fn(), stopPropagation: vi.fn() }, options)
      return options.onRemoveKeyframes.mock.calls.length + options.onNudge.mock.calls.length
    }
    expect(press('Delete', false)).toBe(1)
    expect(press('ArrowRight', false)).toBe(1)
    expect(press('Delete', true)).toBe(0)
    expect(press('ArrowRight', true)).toBe(0)
  })
})
