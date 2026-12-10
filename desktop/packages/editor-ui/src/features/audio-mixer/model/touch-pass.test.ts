import { describe, expect, it } from 'vitest'
import { clockFrame, clockJumped, TouchPass, type AudioClockSample } from './touch-pass'

const at = (timeSeconds: number, atMs: number, playing = true): AudioClockSample => ({
  timeSeconds,
  atMs,
  playing,
})

describe('audio clock', () => {
  it('runs on from the last reading in fractional frames', () => {
    expect(clockFrame(at(2, 1000), 1000, 30)).toBe(60)
    expect(clockFrame(at(2, 1000), 1010, 30)).toBeCloseTo(60.3)
    expect(clockFrame(at(2, 1000, false), 1500, 30)).toBe(60)
  })

  it('tells a seek or loop from steady playback and from a stall', () => {
    expect(clockJumped(at(1, 0), at(1.05, 50))).toBe(false)
    expect(clockJumped(at(1, 0), at(1, 400))).toBe(false)
    expect(clockJumped(at(5, 0), at(0.2, 30))).toBe(true)
    expect(clockJumped(at(1, 0), at(4, 30))).toBe(true)
  })
})

describe('touch pass', () => {
  it('stamps fractional frames that never go back', () => {
    const pass = new TouchPass(at(1, 0), 24)
    pass.stamp(-6, 0)
    pass.stamp(-5, 21)
    expect(pass.points[0]).toEqual([24, -6])
    expect(pass.points[1]?.[0]).toBeCloseTo(24.504)
    expect(Number.isInteger(pass.points[1]?.[0])).toBe(false)

    // The next reading lags the run-on estimate: frames hold instead of stepping back.
    expect(pass.sync(at(1.01, 30))).toBe(true)
    pass.stamp(-4, 30)
    const frames = pass.points.map(([frame]) => frame)
    expect(frames).toEqual([...frames].sort((a, b) => a - b))
    expect(pass.points.at(-1)?.[1]).toBe(-4)
  })

  it('reports a jump so the pass can end', () => {
    const pass = new TouchPass(at(10, 0), 30)
    expect(pass.sync(at(0, 40))).toBe(false)
  })
})
