import { describe, expect, it } from 'vitest'
import { resizeCanvas } from './resize-canvas'

const LIMITS = { min: { width: 2, height: 2 }, max: { width: 7680, height: 4320 } }
const HD = { width: 1920, height: 1080 }

describe('resizeCanvas', () => {
  it('changes one side and keeps it even', () => {
    expect(resizeCanvas(HD, 'width', 1281, false, LIMITS)).toEqual({ width: 1282, height: 1080 })
    expect(resizeCanvas(HD, 'height', 721, false, LIMITS)).toEqual({ width: 1920, height: 722 })
  })

  it('keeps the shape when the sides are linked', () => {
    expect(resizeCanvas(HD, 'width', 3840, true, LIMITS)).toEqual({ width: 3840, height: 2160 })
    expect(resizeCanvas(HD, 'height', 540, true, LIMITS)).toEqual({ width: 960, height: 540 })
  })

  it('stays inside the limits on both sides', () => {
    expect(resizeCanvas({ width: 1080, height: 1920 }, 'width', 7680, true, LIMITS)).toEqual({
      width: 7680,
      height: 4320,
    })
    expect(resizeCanvas(HD, 'width', 0, false, LIMITS)).toEqual({ width: 2, height: 1080 })
  })
})
