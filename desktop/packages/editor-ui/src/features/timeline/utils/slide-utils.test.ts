import { describe, expect, it } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import { makeTimelineAudioItem, makeTimelineVideoItem } from '../test-helpers'
import { computeSlideContinuitySourceDelta, computeSlideCounterpartSourceDelta } from './slide-utils'

/** A razor's three pieces of one take on V1: source frames 100..200, 200..250 and 250..350. */
function pieces(): [TimelineItem, TimelineItem, TimelineItem] {
  const piece = (id: string, from: number, frames: number, start: number) =>
    makeTimelineVideoItem({
      id,
      trackId: 'v1',
      from,
      durationInFrames: frames,
      mediaId: 'm1',
      originId: 'take-1',
      sourceStart: start,
      sourceEnd: start + frames,
      sourceDuration: 1000,
      sourceFps: 30,
    })
  return [piece('l', 0, 100, 100), piece('m', 100, 50, 200), piece('r', 150, 100, 250)]
}

describe('computeSlideCounterpartSourceDelta', () => {
  it('slips the sound under a slid piece by the picture slip even where its own cuts differ', () => {
    const [l, m, r] = pieces()
    const sound = makeTimelineAudioItem({
      id: 'ma',
      trackId: 'a1',
      from: 100,
      durationInFrames: 50,
      mediaId: 'm1',
      sourceStart: 200,
      sourceEnd: 250,
      sourceFps: 30,
    })
    const picture = computeSlideContinuitySourceDelta(m, l, r, 12, 30)

    expect(picture).toBe(12)
    // The sound has no neighbours of its own, so its own continuity would keep it still.
    expect(computeSlideContinuitySourceDelta(sound, null, null, 12, 30)).toBe(0)
    expect(computeSlideCounterpartSourceDelta(m, sound, picture, 30)).toBe(12)
  })

  it('converts the slip into the counterpart source frames', () => {
    const [, m] = pieces()
    const sound = makeTimelineAudioItem({ id: 'ma', trackId: 'a1', sourceFps: 60 })

    expect(computeSlideCounterpartSourceDelta(m, sound, 12, 30)).toBe(24)
    expect(computeSlideCounterpartSourceDelta(m, sound, 0, 30)).toBe(0)
  })
})
