import { beforeEach, describe, expect, it } from 'vitest'
import { usePlaybackStore } from '@/shared/state/playback'
import type { ItemKeyframes } from '@/types/keyframe'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineItemsTestState,
} from '../../test-helpers'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useSessionStore } from '../session-store'
import { updateItemsTransformMap } from './transform-actions'
import { getTypedValueBlock, storeTypedTransforms, storeTypedValue } from './typed-value-actions'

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
