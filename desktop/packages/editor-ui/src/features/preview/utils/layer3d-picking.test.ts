import { describe, expect, it } from 'vitest'
import type { ResolvedTransform } from '@/types/transform'
import { isNullLayer, isPointInPolygon, layersAtPoint, orderByDepth } from './layer3d-picking'

const flat = (x: number, y: number, width: number, height: number): ResolvedTransform => ({
  x,
  y,
  width,
  height,
  anchorX: width / 2,
  anchorY: height / 2,
  rotation: 0,
  opacity: 1,
  cornerRadius: 0,
})
const slanted: [number, number][] = [
  [100, 0],
  [200, 0],
  [100, 100],
  [0, 100],
]

describe('3D layer picking', () => {
  it('follows the outline, not its box', () => {
    expect(isPointInPolygon({ x: 100, y: 50 }, slanted)).toBe(true)
    expect(isPointInPolygon({ x: 10, y: 10 }, slanted)).toBe(false)
    expect(isPointInPolygon({ x: 10, y: 10 }, [])).toBe(false)
  })

  it('puts the nearest 3D layer last and leaves flat layers in their place', () => {
    const items = ['near', 'flat', 'far'].map((id) => ({ id }))
    expect(orderByDepth(items, { near: { depth: 10 }, far: { depth: 900 } }).map((i) => i.id)).toEqual([
      'far',
      'flat',
      'near',
    ])
  })

  it('finds flat and 3D layers under a point, and none that is behind the camera', () => {
    const items = ['flat', 'solid', 'behind'].map((id) => ({ id }))
    const layouts = {
      solid: { depth: 10, outline: slanted },
      behind: { depth: -5, outline: [] as [number, number][] },
    }
    const transforms = new Map([
      ['flat', flat(0, 0, 40, 40)],
      ['behind', flat(0, 0, 400, 400)],
    ])
    const at = (x: number, y: number) =>
      layersAtPoint(items, { x, y }, { width: 200, height: 100 }, transforms, layouts).map((i) => i.id)
    expect(at(100, 50)).toEqual(['flat', 'solid'])
    expect(at(150, 10)).toEqual(['solid'])
    expect(at(10, 10)).toEqual([])
  })

  it('knows a null by both of its names', () => {
    expect([{ type: 'null' }, { type: 'controller' }, { type: 'text' }].map(isNullLayer)).toEqual([
      true,
      true,
      false,
    ])
  })
})
