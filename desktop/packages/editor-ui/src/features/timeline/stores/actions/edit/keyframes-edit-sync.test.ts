import { beforeEach, describe, expect, it } from 'vitest'
import type { TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '../../items-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useTimelineCommandStore } from '../../timeline-command-store'
import { interpolatePropertyValue } from '@/features/keyframes/utils/interpolation'
import { interpolateVectorPropertyValue } from '@/features/keyframes/utils/vector-interpolation'
import { splitItem } from './split-actions'
import { trimItemStart, rippleTrimItem, rollingTrimItems, slideItem } from './trim-actions'
import { joinItems } from './join-actions'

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
    sourceStart: 30,
    sourceEnd: 90,
    sourceDuration: 300,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

describe('UI-3 split, start-trim (normal/ripple/rolling/slide), and join keyframe sync', () => {
  beforeEach(() => {
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([])
    useKeyframesStore.getState().setKeyframes([])
    useTransitionsStore.getState().setTransitions([])
    useTimelineCommandStore.getState().clearHistory()
  })

  it('preserves scalar keyframes, vector keyframes, links, and expressions across splitItem', () => {
    useItemsStore.getState().setItems([makeVideo({ id: 'vid-1', from: 0, durationInFrames: 60 })])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'vid-1',
        properties: [
          {
            property: 'x',
            keyframes: [
              { id: 'kf-x-0', frame: 0, value: 0, easing: 'linear' },
              { id: 'kf-x-60', frame: 60, value: 100, easing: 'linear' },
            ],
          },
        ],
        vectorProperties: [
          {
            property: 'position',
            keyframes: [
              { id: 'vkf-0', frame: 0, value: { x: 10, y: 20 }, easing: 'linear' },
              { id: 'vkf-60', frame: 60, value: { x: 70, y: 80 }, easing: 'linear' },
            ],
          },
        ],
        propertyLinks: [
          {
            type: 'link',
            targetProperty: 'rotation',
            sourceItemId: 'leader-1',
            sourceProperty: 'rotation',
            enabled: true,
            timeOffsetFrames: 0,
          },
        ],
        expressions: [
          {
            type: 'expression',
            targetProperty: 'opacity',
            source: '0.5',
            enabled: true,
          },
        ],
      },
    ])

    const split = splitItem('vid-1', 30)
    expect(split).not.toBeNull()
    const leftId = split!.leftItem.id
    const rightId = split!.rightItem.id

    const leftKfs = useKeyframesStore.getState().getAllKeyframesForProperty(leftId, 'x')
    const rightKfs = useKeyframesStore.getState().getAllKeyframesForProperty(rightId, 'x')

    expect(interpolatePropertyValue(leftKfs, 30, 0)).toBeCloseTo(50, 5)
    expect(interpolatePropertyValue(rightKfs, 0, 0)).toBeCloseTo(50, 5)
    expect(interpolatePropertyValue(rightKfs, 30, 0)).toBeCloseTo(100, 5)

    const rightVecKfs = useKeyframesStore.getState().getVectorKeyframesForProperty(rightId, 'position')
    expect(interpolateVectorPropertyValue('position', rightVecKfs, 0, { x: 0, y: 0 }, 30)).toEqual({
      x: 40,
      y: 50,
    })
    expect(interpolateVectorPropertyValue('position', rightVecKfs, 30, { x: 0, y: 0 }, 30)).toEqual({
      x: 70,
      y: 80,
    })

    const rightEntry = useKeyframesStore.getState().getKeyframesForItem(rightId)
    expect(rightEntry?.propertyLinks).toHaveLength(1)
    expect(rightEntry?.expressions).toHaveLength(1)
  })

  it('shifts keyframes on normal trimItemStart so they stay pinned to absolute timeline frames', () => {
    useItemsStore.getState().setItems([makeVideo({ id: 'vid-1', from: 0, durationInFrames: 60 })])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'vid-1',
        properties: [
          {
            property: 'x',
            keyframes: [
              { id: 'kf-0', frame: 0, value: 0, easing: 'linear' },
              { id: 'kf-60', frame: 60, value: 100, easing: 'linear' },
            ],
          },
        ],
        vectorProperties: [
          {
            property: 'position',
            keyframes: [{ id: 'vkf-30', frame: 30, value: { x: 50, y: 50 }, easing: 'linear' }],
          },
        ],
      },
    ])

    trimItemStart('vid-1', 15)

    const item = useItemsStore.getState().itemById['vid-1']!
    expect(item.from).toBe(15)
    const xKfs = useKeyframesStore.getState().getAllKeyframesForProperty('vid-1', 'x')
    expect(xKfs.map((k) => k.frame)).toEqual([-15, 45])
    expect(interpolatePropertyValue(xKfs, 0, 0)).toBeCloseTo(25, 5)

    const posKfs = useKeyframesStore.getState().getVectorKeyframesForProperty('vid-1', 'position')
    expect(posKfs.map((k) => k.frame)).toEqual([15])
  })

  it('shifts keyframes on rippleTrimItem, rollingTrimItems, and slideItem start-trim paths', () => {
    // 1. Ripple start trim
    useItemsStore.getState().setItems([makeVideo({ id: 'rip-1', from: 0, durationInFrames: 60 })])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'rip-1',
        properties: [
          { property: 'x', keyframes: [{ id: 'rk1', frame: 40, value: 80, easing: 'linear' }] },
        ],
      },
    ])
    rippleTrimItem('rip-1', 'start', 15)
    expect(
      useKeyframesStore.getState().getAllKeyframesForProperty('rip-1', 'x').map((k) => k.frame),
    ).toEqual([25])

    // 2. Rolling edit shifts right clip keyframes
    useItemsStore.getState().setItems([
      makeVideo({ id: 'left', from: 0, durationInFrames: 60 }),
      makeVideo({ id: 'right', from: 60, durationInFrames: 60 }),
    ])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'right',
        properties: [
          { property: 'x', keyframes: [{ id: 'roll-k1', frame: 30, value: 90, easing: 'linear' }] },
        ],
      },
    ])
    rollingTrimItems('left', 'right', 10)
    expect(useItemsStore.getState().itemById['right']!.from).toBe(70)
    expect(
      useKeyframesStore.getState().getAllKeyframesForProperty('right', 'x').map((k) => k.frame),
    ).toEqual([20])

    // 3. Slide edit shifts right neighbor keyframes
    useItemsStore.getState().setItems([
      makeVideo({ id: 's-left', from: 0, durationInFrames: 60 }),
      makeVideo({ id: 's-mid', from: 60, durationInFrames: 30 }),
      makeVideo({ id: 's-right', from: 90, durationInFrames: 60 }),
    ])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 's-right',
        properties: [
          { property: 'x', keyframes: [{ id: 'sl-k1', frame: 30, value: 75, easing: 'linear' }] },
        ],
      },
    ])
    slideItem('s-mid', 10, 's-left', 's-right')
    expect(useItemsStore.getState().itemById['s-right']!.from).toBe(100)
    expect(
      useKeyframesStore.getState().getAllKeyframesForProperty('s-right', 'x').map((k) => k.frame),
    ).toEqual([20])
  })

  it('merges and shifts right-clip keyframes on joinItems instead of deleting them', () => {
    useItemsStore.getState().setItems([
      makeVideo({ id: 'part-1', from: 0, durationInFrames: 30, originId: 'orig-1', sourceStart: 0, sourceEnd: 30 }),
      makeVideo({ id: 'part-2', from: 30, durationInFrames: 30, originId: 'orig-1', sourceStart: 30, sourceEnd: 60 }),
    ])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'part-1',
        properties: [
          { property: 'x', keyframes: [{ id: 'j1', frame: 0, value: 0, easing: 'linear' }] },
        ],
      },
      {
        itemId: 'part-2',
        properties: [
          { property: 'x', keyframes: [{ id: 'j2', frame: 30, value: 100, easing: 'linear' }] },
        ],
        vectorProperties: [
          {
            property: 'position',
            keyframes: [{ id: 'jv2', frame: 15, value: { x: 200, y: 300 }, easing: 'linear' }],
          },
        ],
      },
    ])

    joinItems(['part-1', 'part-2'])

    const mergedX = useKeyframesStore.getState().getAllKeyframesForProperty('part-1', 'x')
    expect(mergedX.map((k) => ({ frame: k.frame, value: k.value }))).toEqual([
      { frame: 0, value: 0 },
      { frame: 60, value: 100 },
    ])
    const mergedPos = useKeyframesStore.getState().getVectorKeyframesForProperty('part-1', 'position')
    expect(mergedPos.map((k) => ({ frame: k.frame, value: k.value }))).toEqual([
      { frame: 45, value: { x: 200, y: 300 } },
    ])
    expect(useKeyframesStore.getState().getKeyframesForItem('part-2')).toBeUndefined()
  })
})
