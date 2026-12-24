import { beforeEach, describe, expect, it, vi } from 'vitest'
import { usePlaybackStore } from '@/shared/state/playback'
import { propertyOnItem } from '@/shared/utils/property-on-item'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TextAnimator } from '@/types/text-animator'
import type { TextItem } from '@/types/timeline'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineItemsTestState,
} from '../../test-helpers'
import { commitEffectParams } from '@/features/effects/utils/effect-selection'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useSessionStore } from '../session-store'
import { updateItemsTransformMap } from './transform-actions'
import {
  getSelectionValueBlock,
  getTypedValueBlock,
  storeTypedTransforms,
  storeTypedValue,
} from './typed-value-actions'

const MOVING: ItemKeyframes = {
  itemId: 'moving',
  properties: [
    { property: 'opacity', keyframes: [{ id: 'o0', frame: 0, value: 1, easing: 'linear' }] },
  ],
  vectorProperties: [
    {
      property: 'position',
      keyframes: [{ id: 'p0', frame: 0, value: { x: 10, y: 20 }, easing: 'linear' }],
    },
  ],
}

const itemOf = (id: string) => useItemsStore.getState().itemById[id]!
const lanesOf = (id: string) => useKeyframesStore.getState().keyframesByItemId[id]
const flush = () => useSessionStore.getState().flush()

describe('values typed for animated clips', () => {
  beforeEach(() => {
    resetTimelineItemsTestState()
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: 1 }),
    ])
    const box = { x: 0, y: 0, width: 200, height: 100, rotation: 0, opacity: 1 }
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'moving', trackId: 'v1', from: 100, durationInFrames: 60, transform: box }),
      makeTimelineVideoItem({ id: 'still', trackId: 'v2', from: 0, durationInFrames: 300, transform: box }),
    ])
    useKeyframesStore.getState().setKeyframes([MOVING])
    useSessionStore.getState().clearHistory()
    installTestSessionBridge()
  })

  it('cannot take a value for an animated property with the playhead off the clip', () => {
    const item = itemOf('moving')
    expect(getTypedValueBlock(item, MOVING, 'opacity', 99)).toBe('outside')
    expect(getTypedValueBlock(item, MOVING, 'x', 160)).toBe('outside')
    expect(getTypedValueBlock(item, MOVING, 'opacity', 130)).toBeNull()
    expect(getTypedValueBlock(item, MOVING, 'x', 130)).toBeNull()
    expect(getTypedValueBlock(item, MOVING, 'rotation', 0)).toBeNull()
    expect(getTypedValueBlock(itemOf('still'), undefined, 'opacity', 999)).toBeNull()
  })

  it('stores a key on the animated clip and the value on the other, in one undo step', async () => {
    usePlaybackStore.setState({ currentFrame: 130 })
    const depth = useSessionStore.getState().undoDepth
    storeTypedValue(['moving', 'still'], 'opacity', 0.5, (ids) =>
      updateItemsTransformMap(new Map(ids.map((id) => [id, { opacity: 0.5 }]))),
    )
    await flush()
    const keys = lanesOf('moving')?.properties[0]?.keyframes
    expect(keys?.map(({ frame, value }) => [frame, value])).toEqual([[0, 1], [30, 0.5]])
    expect(itemOf('moving').transform?.opacity).toBe(1)
    expect(itemOf('still').transform?.opacity).toBe(0.5)
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)
  })

  it('leaves an animated clip alone where it can take no key', async () => {
    usePlaybackStore.setState({ currentFrame: 20 })
    const storeRest = vi.fn()
    storeTypedValue(['moving', 'still'], 'opacity', 0.5, storeRest)
    expect(storeRest).toHaveBeenCalledWith(['still'])

    const typed = { values: { opacity: 0.5, rotation: 5 }, shown: {}, base: { width: 200, height: 100 } }
    storeTypedTransforms(new Map([['moving', typed], ['still', typed]]), updateItemsTransformMap)
    await flush()
    expect(itemOf('moving').transform).toMatchObject({ opacity: 1, rotation: 5 })
    expect(itemOf('still').transform).toMatchObject({ opacity: 0.5, rotation: 5 })
  })

  it('knows an animated effect by the id it has on each selected clip', () => {
    const blur = (id: string) => ({
      id,
      enabled: true,
      effect: { type: 'gpu-effect' as const, gpuEffectType: 'gpu-blur', params: { radius: 4 } },
    })
    const items = ['still', 'moving'].map((id) => ({
      ...itemOf(id),
      effects: [blur(`blur-${id}`)],
    }))
    const lanes: ItemKeyframes = {
      itemId: 'moving',
      properties: [
        {
          property: 'effect:gpu-blur:blur-moving:radius',
          keyframes: [{ id: 'r0', frame: 0, value: 4, easing: 'linear' }],
        },
      ],
    }
    const block = (frame: number) =>
      getSelectionValueBlock(items, [undefined, lanes], ['effect:gpu-blur:blur-still:radius'], frame)
    expect(block(20)).toBe('outside')
    expect(block(130)).toBeNull()
  })

  it('keys a text animator by the id it has on each selected clip', () => {
    const title = (id: string) =>
      ({
        ...itemOf(id),
        type: 'text',
        textAnimators: [
          {
            id: `in-${id}`,
            properties: { opacity: 0 },
            selectors: [{ id: `range-${id}`, type: 'range' }],
          } as unknown as TextAnimator,
        ],
      }) as unknown as TextItem
    const [still, moving] = [title('still'), title('moving')]
    expect(propertyOnItem(moving, still, 'textSelector:in-still:range-still:start')).toBe(
      'textSelector:in-moving:range-moving:start',
    )
    expect(propertyOnItem(itemOf('moving'), still, 'textAnimator:in-still:opacity')).toBeNull()

    useItemsStore.getState().setItems([still, moving])
    const property = 'textAnimator:in-moving:opacity' as const
    const key = { id: 'a0', frame: 0, value: 0, easing: 'linear' as const }
    useKeyframesStore.getState().setKeyframes([{ itemId: 'moving', properties: [{ property, keyframes: [key] }] }])
    const storeRest = vi.fn()
    const store = () => storeTypedValue(['still', 'moving'], 'textAnimator:in-still:opacity', 40, storeRest)
    const values = () => lanesOf('moving')?.properties[0]?.keyframes.map(({ frame, value }) => [frame, value])

    usePlaybackStore.setState({ currentFrame: 20 })
    store()
    expect(values()).toEqual([[0, 0]])
    usePlaybackStore.setState({ currentFrame: 130 })
    store()
    expect(values()).toEqual([[0, 0], [30, 40]])
    expect(storeRest.mock.calls).toEqual([[['still']], [['still']]])
  })

  it('leaves the stored value of a keyed effect alone where it can take no key', () => {
    const effect = { type: 'gpu-effect' as const, gpuEffectType: 'gpu-color-wheels', params: { temperature: 4, tint: 1 } }
    const item = { ...itemOf('moving'), effects: [{ id: 'grade', enabled: true, effect }] }
    useItemsStore.getState().setItems([item])
    const property = 'effect:gpu-color-wheels:grade:temperature' as const
    const key = { id: 'r0', frame: 0, value: 4, easing: 'linear' as const }
    useKeyframesStore.getState().setKeyframes([{ itemId: 'moving', properties: [{ property, keyframes: [key] }] }])
    commitEffectParams([item], (own) => own.effects?.[0], { temperature: 9, tint: 2 }, 20)
    expect(itemOf('moving').effects?.[0]?.effect).toMatchObject({ params: { temperature: 4, tint: 2 } })
    expect(lanesOf('moving')?.properties[0]?.keyframes).toHaveLength(1)
  })

  it('puts X in a position key together with the Y on screen', async () => {
    usePlaybackStore.setState({ currentFrame: 130 })
    const typed = { values: { x: 300 }, shown: { x: 10, y: 20 }, base: { width: 200, height: 100 } }
    storeTypedTransforms(new Map([['moving', typed], ['still', typed]]), updateItemsTransformMap)
    await flush()
    const keys = lanesOf('moving')?.vectorProperties?.[0]?.keyframes
    expect(keys?.map(({ frame, value }) => [frame, value])).toEqual([
      [0, { x: 10, y: 20 }],
      [30, { x: 300, y: 20 }],
    ])
    expect(itemOf('moving').transform?.x).toBe(0)
    expect(itemOf('still').transform?.x).toBe(300)
  })
})
