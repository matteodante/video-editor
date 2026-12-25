import { beforeEach, describe, expect, it } from 'vitest'
import type { ShapeItem, TextItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import {
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
  setDefaultRootTimelineTracks,
} from '@/features/timeline/test-helpers'
import { createKeyframesApi } from './keyframes'

describe('studio.keyframes value validation (requireValue)', () => {
  const api = createKeyframesApi()

  beforeEach(() => {
    resetTimelineCompositionTestState()
    setDefaultRootTimelineTracks()

    const videoClip = makeTimelineVideoItem({
      id: 'vid-1',
      from: 0,
      durationInFrames: 90,
    })
    const shapeClip: ShapeItem = {
      id: 'shape-1',
      type: 'shape',
      trackId: 'track-1',
      from: 0,
      durationInFrames: 90,
      label: 'Shape',
      shapeType: 'rectangle',
      fillColor: '#ffffff',
    }
    const textClip: TextItem = {
      id: 'text-1',
      type: 'text',
      trackId: 'track-1',
      from: 0,
      durationInFrames: 90,
      label: 'Title',
      text: 'Hello',
      fontSize: 48,
      color: '#ffffff',
    }
    useItemsStore.getState().setItems([videoClip, shapeClip, textClip])
  })

  it('accepts multi-turn rotation, deep negative volume, and 0..100 trimPathEnd', () => {
    expect(() => api.add('vid-1', 'rotation', 10, 1080)).not.toThrow()
    expect(() => api.add('vid-1', 'volume', 10, -90)).not.toThrow()
    expect(() => api.add('shape-1', 'trimPathEnd', 10, 100)).not.toThrow()

    expect(api.list('vid-1', 'rotation')[0]?.value).toBe(1080)
    expect(api.list('vid-1', 'volume')[0]?.value).toBe(-90)
    expect(api.list('shape-1', 'trimPathEnd')[0]?.value).toBe(100)
  })

  it('rejects out-of-range fontSize and trimPathEnd with INVALID_ARGUMENT', () => {
    expect(() => api.add('text-1', 'fontSize', 10, 0)).toThrowError(/fontSize|INVALID_ARGUMENT/i)
    expect(() => api.add('shape-1', 'trimPathEnd', 10, 101)).toThrowError(
      /trimPathEnd|INVALID_ARGUMENT/i,
    )
  })
})
