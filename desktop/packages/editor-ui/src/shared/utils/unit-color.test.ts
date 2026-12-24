import { describe, expect, it } from 'vitest'
import { hexToRgbUnit, rgbUnitToHex } from './unit-color'

describe('unit colours', () => {
  it('reads and writes hex codes', () => {
    expect(rgbUnitToHex([1, 0.5, 0, 0.75])).toBe('#ff8000')
    expect(hexToRgbUnit('#336699')).toEqual([0.2, 0.4, 0.6])
    expect(hexToRgbUnit('#369')).toEqual([0.2, 0.4, 0.6])
    expect(hexToRgbUnit('nope')).toEqual([1, 1, 1])
  })
})
