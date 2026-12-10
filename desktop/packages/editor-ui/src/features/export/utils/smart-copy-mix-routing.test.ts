import { describe, expect, it } from 'vitest'
import type { TimelineTrack } from '@/types/timeline'
import { hasTrackMixRouting } from './smart-copy'

const track = (routing: Partial<TimelineTrack> = {}): TimelineTrack =>
  ({
    id: 't1',
    name: 'A1',
    height: 72,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    order: 0,
    items: [],
    ...routing,
  }) as TimelineTrack

describe('smart copy and the track mixer', () => {
  it('copies a track the mixer leaves alone', () => {
    expect(hasTrackMixRouting(track())).toBe(false)
    expect(hasTrackMixRouting(track({ pan: 0, sends: [], automation: { volume: [] } }))).toBe(false)
  })

  it('re-encodes a panned, routed, sending or automated track', () => {
    expect(hasTrackMixRouting(track({ pan: -0.5 }))).toBe(true)
    expect(hasTrackMixRouting(track({ outputBusId: 'bus-1' }))).toBe(true)
    expect(hasTrackMixRouting(track({ sends: [{ busId: 'bus-1' }] }))).toBe(true)
    expect(hasTrackMixRouting(track({ automation: { pan: [{ frame: 0, value: 1, easing: 'linear' }] } }))).toBe(true)
  })
})
