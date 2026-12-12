import { beforeEach, describe, expect, it } from 'vitest'
import type { AudioItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { clipSourcePosition } from '@/studio/speed'
import { useItemsStore } from '../../items-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useSessionStore } from '../../session-store'
import { resolveKeyframedScalarValue } from '@/features/keyframes/utils/session-evaluation'
import { interpolateVectorPropertyValue } from '@/features/keyframes/utils/vector-interpolation'
import { splitItem } from './split-actions'
import { trimItemStart } from './trim-actions'
import { joinItems } from './join-actions'
import { rateStretchItem } from './rate-stretch-actions'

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

describe('UI-3 split, start-trim, and join keyframe sync', () => {
  beforeEach(() => {
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([])
    useKeyframesStore.getState().setKeyframes([])
    useTransitionsStore.getState().setTransitions([])
    useSessionStore.getState().clearHistory()
  })

  it('preserves scalar keyframes, vector keyframes, links, and expressions across splitItem', async () => {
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

    const split = await splitItem('vid-1', 30)
    expect(split).not.toBeNull()
    const leftId = split!.leftItem.id
    const rightId = split!.rightItem.id

    const leftKfs = useKeyframesStore.getState().getAllKeyframesForProperty(leftId, 'x')
    const rightKfs = useKeyframesStore.getState().getAllKeyframesForProperty(rightId, 'x')

    expect(resolveKeyframedScalarValue(leftKfs, 30, 0)).toBeCloseTo(50, 5)
    expect(resolveKeyframedScalarValue(rightKfs, 0, 0)).toBeCloseTo(50, 5)
    expect(resolveKeyframedScalarValue(rightKfs, 30, 0)).toBeCloseTo(100, 5)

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

  it('preserves nonlinear and spatial segments across a cut and scales off-clip anchors on rate stretch', async () => {
    useItemsStore.getState().setItems([makeVideo({ id: 'v', from: 10, durationInFrames: 50, sourceStart: 0, sourceEnd: 50 })])
    const keys = [
      { id: 'a', frame: 0, value: 0, easing: 'ease-in' as const },
      { id: 'b', frame: 50, value: 100, easing: 'linear' as const },
    ]
    const spatial = { inTangent: { x: 0, y: 1 }, outTangent: { x: 15, y: 25 } }
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'v',
        properties: [{ property: 'timeRemap', keyframes: keys }],
        vectorProperties: [
          {
            property: 'position',
            keyframes: keys.map((k) => ({ ...k, easing: 'linear', spatial, value: { x: k.value, y: 0 } })),
          },
        ],
      },
    ])
    const split = (await splitItem('v', 30))!
    const rightId = split.rightItem.id
    const store = useKeyframesStore.getState()
    for (const [id, offset] of [['v', 0], [rightId, 20]] as const) {
      const scalar = store.getAllKeyframesForProperty(id, 'timeRemap')
      const vector = store.getVectorKeyframesForProperty(id, 'position')
      expect(scalar.map((k) => k.frame + offset)).toEqual([0, 50])
      expect(scalar[0]?.easing).toBe('ease-in')
      expect(vector.map((k) => k.frame + offset)).toEqual([0, 50])
      expect(vector[0]?.spatial).toEqual(spatial)
    }

    // Stretch right piece (30 frames -> 60 frames, 0.5x speed): off-clip anchor at -20 must scale to -40,
    // not clamp to 0, and anchor at 30 must scale to 60.
    rateStretchItem(rightId, 30, 60, 0.5)
    const rightAfterStretch = useKeyframesStore.getState().getAllKeyframesForProperty(rightId, 'timeRemap')
    expect(rightAfterStretch.map((k) => k.frame)).toEqual([-40, 60])

    // Stretch left piece (20 frames -> 40 frames, 0.5x speed): off-clip anchor at 50 must scale to 100.
    rateStretchItem('v', 10, 40, 0.5)
    const leftAfterStretch = useKeyframesStore.getState().getAllKeyframesForProperty('v', 'timeRemap')
    expect(leftAfterStretch.map((k) => k.frame)).toEqual([0, 100])
  })

  it('preserves exact fractional sourceStart when splitting audio items across differing frame rates', async () => {
    const audioTrack: TimelineTrack = { ...makeTrack(), id: 'track-a1', name: 'A1', kind: 'audio', order: 1 }
    useItemsStore.getState().setTracks([makeTrack(), audioTrack])
    for (const [cut, expectedStart] of [
      [10, 8],
      [11, 8.8],
      [12, 9.6],
    ] as const) {
      const audio: AudioItem = {
        id: 'aud-1',
        type: 'audio',
        trackId: 'track-a1',
        from: 0,
        durationInFrames: 60,
        label: 'Audio',
        mediaId: 'm1',
        src: 'blob:audio',
        sourceStart: 0,
        sourceEnd: 48,
        sourceDuration: 72,
        sourceFps: 24,
        speed: 1,
      }
      useItemsStore.getState().setItems([audio])
      const result = (await splitItem('aud-1', cut))!
      expect(result.leftItem.sourceEnd).toBeCloseTo(expectedStart, 9)
      expect(result.rightItem.sourceStart).toBeCloseTo(expectedStart, 9)
      // Must survive store normalization without integer rounding.
      expect(useItemsStore.getState().itemById[result.rightItem.id]?.sourceStart).toBeCloseTo(expectedStart, 9)
    }
  })

  it('preserves every source frame when splitting a half-speed reversed video clip at an odd frame', async () => {
    const clip = makeVideo({
      id: 'rev',
      from: 0,
      durationInFrames: 40,
      sourceStart: 10,
      sourceEnd: 30,
      sourceDuration: 90,
      sourceFps: 30,
      speed: 0.5,
      isReversed: true,
    })
    const expected = Array.from({ length: 40 }, (_, i) => clipSourcePosition(clip, i, 30).frame)
    useItemsStore.getState().setItems([clip])
    const split = (await splitItem('rev', 11))!
    const left = useItemsStore.getState().itemById[split.leftItem.id] as VideoItem
    const right = useItemsStore.getState().itemById[split.rightItem.id] as VideoItem
    const actual = [
      ...Array.from({ length: left.durationInFrames }, (_, i) => clipSourcePosition(left, i, 30).frame),
      ...Array.from({ length: right.durationInFrames }, (_, i) => clipSourcePosition(right, i, 30).frame),
    ]
    expect(actual).toEqual(expected)
    expect(right.sourceFrameOffset).toEqual({ num: 1, den: 2 })
  })

  it('keeps linked 24fps video and audio locked across repeated 1-frame trims in 30fps and preserves reversed trim remainder', async () => {
    const audioTrack: TimelineTrack = { ...makeTrack(), id: 'track-a1', name: 'A1', kind: 'audio' }
    useItemsStore.getState().setTracks([makeTrack(), audioTrack])
    const video = makeVideo({
      id: 'v24',
      from: 0,
      durationInFrames: 60,
      sourceStart: 0,
      sourceEnd: 48,
      sourceDuration: 120,
      sourceFps: 24,
      speed: 1,
    })
    const audio: AudioItem = {
      id: 'a24',
      type: 'audio',
      trackId: 'track-a1',
      from: 0,
      durationInFrames: 60,
      label: 'Clip 24fps Audio',
      mediaId: 'media-1',
      src: 'file:///clip.mp4',
      sourceStart: 0,
      sourceEnd: 48,
      sourceDuration: 120,
      sourceFps: 24,
      speed: 1,
    }
    useItemsStore.getState().setItems([video, audio])

    for (let i = 0; i < 10; i++) {
      await trimItemStart('v24', 1)
      await trimItemStart('a24', 1)
    }

    const vAfter = useItemsStore.getState().itemById['v24'] as VideoItem
    const aAfter = useItemsStore.getState().itemById['a24'] as AudioItem
    expect(vAfter.sourceStart).toBe(8)
    expect(vAfter.sourceFrameOffset).toBeUndefined()
    expect(aAfter.sourceStart).toBeCloseTo(8.0, 9)

    const revClip = makeVideo({
      id: 'rev-trim',
      from: 0,
      durationInFrames: 40,
      sourceStart: 10,
      sourceEnd: 30,
      sourceDuration: 90,
      sourceFps: 30,
      speed: 0.5,
      isReversed: true,
    })
    const fullRevFrames = Array.from({ length: 40 }, (_, i) => clipSourcePosition(revClip, i, 30).frame)
    useItemsStore.getState().setItems([revClip])
    await trimItemStart('rev-trim', 1)
    const revAfter = useItemsStore.getState().itemById['rev-trim'] as VideoItem
    expect(revAfter.sourceFrameOffset).toEqual({ num: 1, den: 2 })
    const trimmedRevFrames = Array.from(
      { length: revAfter.durationInFrames },
      (_, i) => clipSourcePosition(revAfter, i, 30).frame,
    )
    expect(trimmedRevFrames).toEqual(fullRevFrames.slice(1))
  })

  it('shifts keyframes on normal trimItemStart so they stay pinned to absolute timeline frames', async () => {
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

    await trimItemStart('vid-1', 15)

    const item = useItemsStore.getState().itemById['vid-1']!
    expect(item.from).toBe(15)
    const xKfs = useKeyframesStore.getState().getAllKeyframesForProperty('vid-1', 'x')
    expect(xKfs.map((k) => k.frame)).toEqual([-15, 45])
    expect(resolveKeyframedScalarValue(xKfs, 0, 0)).toBeCloseTo(25, 5)

    const posKfs = useKeyframesStore.getState().getVectorKeyframesForProperty('vid-1', 'position')
    expect(posKfs.map((k) => k.frame)).toEqual([15])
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
