import { describe, expect, it } from 'vitest'
import { planSmoothEdit } from './plan'

const clips = ['a', 'b', 'c'].map((id) => ({ id, availableFrames: 1000 }))
const plan = (bars: number[], songEnd: number, barsPerShot = 1) =>
  planSmoothEdit({ bars, barsPerShot, songEnd, clips, footageFor: (frames) => frames })

describe('planSmoothEdit', () => {
  it('cuts on the bars of the song, whatever their length', () => {
    // A waltz at 24 frames a beat whose bars round to 72 or 73 frames, with an upbeat before the first bar.
    expect(plan([24, 96, 169, 241], 300).shots).toEqual([
      { clipId: 'a', from: 24, durationInFrames: 72 },
      { clipId: 'b', from: 96, durationInFrames: 73 },
      { clipId: 'c', from: 169, durationInFrames: 72 },
    ])
  })

  it('makes shots of several bars', () => {
    expect(plan([0, 60, 120, 180, 240], 280, 2).shots.map((shot) => shot.from)).toEqual([0, 120])
  })

  it('uses the last bar only when the song plays it to the end', () => {
    expect(plan([0, 60, 120], 180)).toMatchObject({ afterSong: [], shots: [{}, {}, { from: 120, durationInFrames: 60 }] })
    expect(plan([0, 60, 120], 150)).toMatchObject({ afterSong: ['c'], shots: [{}, {}] })
  })

  it('gives the place of a clip without enough footage to the next one', () => {
    const short = planSmoothEdit({
      bars: [0, 60, 120],
      barsPerShot: 1,
      songEnd: 130,
      clips: [{ id: 'short', availableFrames: 59 }, ...clips],
      footageFor: (frames) => frames,
    })
    expect(short.tooShort).toEqual(['short'])
    expect(short.shots[0]).toEqual({ clipId: 'a', from: 0, durationInFrames: 60 })
  })
})
