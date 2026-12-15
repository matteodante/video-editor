import { describe, expect, it } from 'vitest'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { cloneVolumeKeyframes, repairLegacyAvTrackLayout } from './legacy-av-track-repair'

describe('legacy-av-track-repair canonical 2.1 lanes keyframes', () => {
  it('preserves canonical 2.1 lanes keyframes without throwing during track layout repair', () => {
    const tracks = [
      { id: 't-video', name: 'V1', height: 54, locked: false, visible: true, muted: false, solo: false, order: 0 },
    ] as unknown as TimelineTrack[]
    const items = [
      {
        id: 'shape-1',
        type: 'shape',
        shapeType: 'rectangle',
        trackId: 't-video',
        from: 0,
        durationInFrames: 60,
        label: 'Box',
        fillColor: '#ff0000',
      },
    ] as unknown as TimelineItem[]
    const canonicalKeyframes = [
      {
        itemId: 'shape-1',
        lanes: [
          {
            property: 'opacity',
            keyframes: [
              { id: 'k0', frame: 0, value: 0, easing: 'linear' },
              { id: 'k30', frame: 30, value: 1, easing: 'linear' },
            ],
          },
        ],
        links: [],
        expressions: [],
      },
    ] as unknown as ItemKeyframes[]

    const result = repairLegacyAvTrackLayout({
      tracks,
      items,
      keyframes: canonicalKeyframes,
      fps: 30,
      videoHasAudioByMediaId: {},
    })

    expect(result.changed).toBe(true)
    expect(result.keyframes).toHaveLength(1)
    const preserved = result.keyframes[0] as unknown as {
      itemId: string
      lanes?: Array<{ property: string; keyframes: Array<{ frame: number; value: number }> }>
    }
    expect(preserved.itemId).toBe('shape-1')
    expect(preserved.lanes?.[0]?.property).toBe('opacity')
    expect(preserved.lanes?.[0]?.keyframes).toHaveLength(2)
  })

  it('clones volume keyframes from both canonical lanes and UI properties shapes', () => {
    const canonicalSource = {
      itemId: 'v-1',
      lanes: [
        {
          property: 'volume',
          keyframes: [{ id: 'v0', frame: 0, value: -6, easing: 'linear' }],
        },
      ],
    } as unknown as ItemKeyframes
    const clonedCanonical = cloneVolumeKeyframes(canonicalSource, 'a-1') as unknown as {
      itemId: string
      lanes?: Array<{ property: string; keyframes: Array<{ value: number }> }>
    } | null
    expect(clonedCanonical?.itemId).toBe('a-1')
    expect(clonedCanonical?.lanes?.[0]?.property).toBe('volume')
    expect(clonedCanonical?.lanes?.[0]?.keyframes[0]?.value).toBe(-6)

    const uiSource = {
      itemId: 'v-2',
      properties: [
        {
          property: 'volume',
          keyframes: [{ id: 'v1', frame: 10, value: -3, easing: 'linear' }],
        },
      ],
    } as unknown as ItemKeyframes
    const clonedUi = cloneVolumeKeyframes(uiSource, 'a-2')
    expect(clonedUi?.itemId).toBe('a-2')
    expect(clonedUi?.properties?.[0]?.property).toBe('volume')
    expect(clonedUi?.properties?.[0]?.keyframes[0]?.value).toBe(-3)
  })
})
