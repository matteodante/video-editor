import { describe, expect, it } from 'vitest'
import { formatTimecodeDotFrames, parseTimecode } from './time-utils'

describe('parseTimecode', () => {
  it('reads every form a time is shown in', () => {
    expect(parseTimecode('00:02.15', 30)).toBe(75)
    expect(parseTimecode('00:00:02:15', 30)).toBe(75)
    expect(parseTimecode('01:00:00:00', 25)).toBe(90_000)
    expect(parseTimecode(' 2:15 ', 30)).toBe(75)
  })

  it('gives back the frame that was formatted, at a fractional rate too', () => {
    for (const fps of [23.976, 25, 29.97, 60]) {
      for (const frame of [0, 1, 59, 1_799, 1_800, 4_321]) {
        expect(parseTimecode(formatTimecodeDotFrames(frame, fps), fps)).toBe(frame)
      }
    }
  })

  it('leaves plain numbers and other text to the caller', () => {
    for (const text of ['75', '1.5', '', ':', '1:', 'a:b', '1:2:3:4:5', '-1:00']) {
      expect(parseTimecode(text, 30)).toBeNull()
    }
  })
})
