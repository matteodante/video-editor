import { describe, expect, it } from 'vitest'
import type { ItemKeyframes, KeyframeRef } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import {
  buildMotionSelectionDragState,
  buildMotionSelectionFrameUpdates,
  buildMotionSelectionRetimeUpdates,
} from './motion-keyframe-selection'

function lane(durationInFrames: number, selected: number[], occupied: number[]) {
  const layer: TimelineItem = {
    id: 'layer', type: 'text', label: 'Title', text: 'Title', color: '#ffffff',
    from: 0, trackId: 'v1', durationInFrames,
  }
  const keys: ItemKeyframes = {
    itemId: layer.id,
    properties: [{
      property: 'rotation',
      keyframes: [...selected, ...occupied].map((frame) => ({
        frame, value: frame, id: String(frame), easing: 'linear',
      })),
    }],
  }
  const refs: KeyframeRef[] = selected.map((frame) => ({
    itemId: layer.id, property: 'rotation', keyframeId: String(frame),
  }))
  const items = { layer }
  const state = buildMotionSelectionDragState(refs, { layer: keys }, items)!
  return { items, state }
}

describe('Motion keyframe selection', () => {
  it('keeps joined subframe keys fixed on a zero or blocked drag', () => {
    const { state } = lane(20, [4.5, 6], [4.25, 4.75, 6.25])
    expect([state.minDeltaFrames, state.maxDeltaFrames]).toEqual([0, 0])
    for (const delta of [-1, 0, 1]) {
      expect(buildMotionSelectionFrameUpdates(state, delta).scalar.map((key) => key.frame))
        .toEqual([4.5, 6])
    }
    const free = lane(20, [8.25], [6, 9.5]).state
    expect(buildMotionSelectionFrameUpdates(free, -5).scalar[0]?.frame).toBe(6.25)
    expect(buildMotionSelectionFrameUpdates(free, 5).scalar[0]?.frame).toBe(9.25)
  })

  it('retimes a one-hour clip at 60 fps', () => {
    const duration = 60 * 60 * 60
    const selected = Array.from({ length: 60 }, (_, index) => index * 3600)
    const { state, items } = lane(duration, selected, [])
    const occupied = state.entries[0]!.occupiedFrames
    expect(occupied).toHaveLength(0)
    expect(state.entries.every((entry) => entry.occupiedFrames === occupied)).toBe(true)
    const { scalar } = buildMotionSelectionRetimeUpdates(state, items, 'end', duration - 1, duration)
    expect(scalar).toHaveLength(60)
    expect(scalar[0]?.frame).toBe(0)
    expect(scalar.at(-1)?.frame).toBe(duration - 1)
  })

  it('keeps moved keys between stationary neighbours, without reordering the selection', () => {
    const { state } = lane(100, [17, 15, 25], [28, 12, 21])
    expect(buildMotionSelectionFrameUpdates(state, -50).scalar.map((key) => key.frame))
      .toEqual([15, 13, 23])
    expect(buildMotionSelectionFrameUpdates(state, 50).scalar.map((key) => key.frame))
      .toEqual([19, 17, 27])
  })

  it('matches a frame-by-frame search for every arrangement of stationary neighbours', () => {
    const selected = [0, 4, 7]
    for (let mask = 0; mask < 32; mask++) {
      const occupied = [1, 2, 3, 5, 6].filter((_, bit) => mask & (1 << bit))
      const { state, items } = lane(8, selected, occupied)
      for (const edge of ['start', 'end'] as const) {
        const pivot = edge === 'start' ? 7 : 0
        for (let span = 1; span <= 7; span++) {
          const target = edge === 'start' ? 7 - span : span
          const { scalar } = buildMotionSelectionRetimeUpdates(state, items, edge, target, 8)
          let previous = -1
          const expected = selected.map((frame, index) => {
            const desired = pivot + Math.round((frame - pivot) * (span / 7))
            const free = Array.from({ length: 8 }, (_, f) => f)
              .filter((f) => f > previous && !occupied.includes(f))
            const candidates = free.slice(0, free.length - (selected.length - index - 1))
            previous = candidates.reduce((best, f) =>
              Math.abs(f - desired) < Math.abs(best - desired) ? f : best)
            return previous
          })
          expect(scalar.map((key) => key.frame)).toEqual(expected)
        }
      }
    }
  })
})
