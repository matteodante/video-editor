import { describe, expect, it } from 'vitest'
import type { TrackMatte } from '@/types/masks'
import type { TimelineItem } from '@/types/timeline'
import { NO_LAYER_VALUE } from '@/features/editor/deps/effects-contract'
import {
  getMattedTargets,
  getSharedTrackMatteLayer,
  getSharedTrackMatteMode,
  getTrackMatteLayerOptions,
  isTrackMatteLayer,
  type TrackMatteLayer,
} from './track-matte'

function layer(id: string, type: TimelineItem['type'], extra: Record<string, unknown> = {}): TimelineItem {
  return { id, type, trackId: 't1', from: 0, durationInFrames: 30, label: id, ...extra } as TimelineItem
}

const matted = (id: string, trackMatte: TrackMatte | null = null) =>
  layer(id, 'video', trackMatte ? { trackMatte } : {}) as TrackMatteLayer

describe('track matte layers', () => {
  it('takes every visual layer but masks, audio, adjustments and controllers', () => {
    const eligible = ['video', 'image', 'text', 'shape', 'composition', 'lottie', 'subtitle'] as const
    for (const type of eligible) expect(isTrackMatteLayer(layer('a', type)), type).toBe(true)
    expect(isTrackMatteLayer(layer('a', 'shape', { isMask: false }))).toBe(true)
    expect(isTrackMatteLayer(layer('a', 'shape', { isMask: true }))).toBe(false)
    for (const type of ['audio', 'adjustment', 'controller'] as const) {
      expect(isTrackMatteLayer(layer('a', type)), type).toBe(false)
    }
  })

  it('offers the eligible layers of the scope, without the selection and its masks', () => {
    const target = matted('target')
    const scope = [
      target,
      layer('title', 'text'),
      layer('mask', 'shape', { isMask: true }),
      layer('box', 'shape'),
      layer('music', 'audio'),
      layer('grade', 'adjustment'),
      layer('rig', 'controller'),
      layer('nested', 'composition'),
      layer('caption', 'subtitle'),
    ]

    expect(getTrackMatteLayerOptions(scope, [target]).map((option) => option.value)).toEqual([
      'title',
      'box',
      'nested',
      'caption',
    ])
  })

  it('leaves out layers whose matte chain leads back to the selection', () => {
    const target = matted('target')
    const scope = [
      target,
      matted('direct', { layerId: 'target', mode: 'alpha' }),
      matted('chained', { layerId: 'direct', mode: 'luma' }),
      matted('loop-a', { layerId: 'loop-b', mode: 'alpha' }),
      matted('loop-b', { layerId: 'loop-a', mode: 'alpha' }),
      matted('free', { layerId: 'missing', mode: 'alpha' }),
    ]

    expect(getTrackMatteLayerOptions(scope, [target]).map((option) => option.value)).toEqual([
      'loop-a',
      'loop-b',
      'free',
    ])
  })

  it('reads the shared layer and mode, None for no matte or one naming a layer no longer offered', () => {
    const scope = [matted('a'), matted('b'), layer('m1', 'image'), layer('m2', 'image')]
    const targets = [
      matted('a', { layerId: 'm1', mode: 'luma' }),
      matted('b', { layerId: 'm1', mode: 'luma' }),
    ]
    const options = getTrackMatteLayerOptions(scope, targets)

    expect(getSharedTrackMatteLayer(targets, options)).toBe('m1')
    expect(getSharedTrackMatteMode(getMattedTargets(targets, options))).toBe('luma')

    const differing = [targets[0]!, matted('b', { layerId: 'm2', mode: 'alpha' })]
    expect(getSharedTrackMatteLayer(differing, options)).toBeUndefined()
    expect(getSharedTrackMatteMode(getMattedTargets(differing, options))).toBeUndefined()

    const unmatted = [matted('a'), matted('b', { layerId: 'deleted', mode: 'alpha' })]
    expect(getSharedTrackMatteLayer(unmatted, options)).toBe(NO_LAYER_VALUE)
    expect(getMattedTargets(unmatted, options)).toEqual([])
  })
})
