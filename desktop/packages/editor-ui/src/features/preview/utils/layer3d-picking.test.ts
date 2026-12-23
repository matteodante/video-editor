import { describe, expect, it } from 'vitest'
import type { ResolvedTransform } from '@/types/transform'
import { isNullLayer } from '@/shared/timeline/null-layer'
import { isPointInPolygon, layersAtPoint, orderByDepth } from './layer3d-picking'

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

const facing = (near: number, bin: number) => ({
  bin,
  nearness: [0, 0, near] as const,
  outline: slanted,
})

describe('3D layer picking', () => {
  it('follows the outline, not its box', () => {
    expect(isPointInPolygon({ x: 100, y: 50 }, slanted)).toBe(true)
    expect(isPointInPolygon({ x: 10, y: 10 }, slanted)).toBe(false)
    expect(isPointInPolygon({ x: 10, y: 10 }, [])).toBe(false)
  })

  it('puts the nearest 3D layer last and leaves flat layers in their place', () => {
    const items = ['near', 'behind-all', 'far'].map((id) => ({ id }))
    const order = (nearBin: number, farBin: number) =>
      orderByDepth(items, { near: facing(9, nearBin), far: facing(1, farBin) }).map((i) => i.id)
    expect(order(0, 0)).toEqual(['far', 'behind-all', 'near'])
    // Something flat was drawn between them: the later one covers the nearer one.
    expect(order(0, 1)).toEqual(['near', 'behind-all', 'far'])
  })

  it('keeps the later track in front at the same distance', () => {
    const items = ['bottom', 'top'].map((id) => ({ id }))
    expect(orderByDepth(items, { bottom: facing(1, 0), top: facing(1, 0) })).toEqual(items)
  })

  it('asks which layer is nearest where the pointer is', () => {
    const items = ['floor', 'card'].map((id) => ({ id }))
    const layouts = {
      floor: { bin: 0, nearness: [0, 0.1, 0] as const, outline: slanted },
      card: facing(5, 0),
    }
    const top = (y: number) => orderByDepth(items, layouts, { x: 100, y }).at(-1)?.id
    expect(top(10)).toBe('card')
    expect(top(90)).toBe('floor')
  })

  it('finds flat and 3D layers under a point, and none that is behind the camera', () => {
    const items = ['flat', 'solid', 'behind'].map((id) => ({ id }))
    const layouts = {
      solid: facing(10, 0),
      behind: { ...facing(-5, 0), outline: [] },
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

  it('turns the box of a flat layer with it', () => {
    const bar = { ...flat(0, 0, 100, 10), rotation: 90 }
    const at = (x: number, y: number) =>
      layersAtPoint([{ id: 'bar' }], { x, y }, { width: 200, height: 200 }, new Map([['bar', bar]]), {})
        .length
    expect([at(100, 140), at(140, 100)]).toEqual([1, 0])
    // Around its left end, the bar hangs down from there.
    bar.anchorX = 0
    expect([at(50, 180), at(100, 140)]).toEqual([1, 0])
    // Mirrored, it goes the other way from the same end.
    Object.assign(bar, { rotation: 0, flipHorizontal: true })
    expect([at(20, 100), at(100, 100)]).toEqual([1, 0])
  })

  it('knows a null by both of its names', () => {
    expect([{ type: 'null' }, { type: 'controller' }, { type: 'text' }].map(isNullLayer)).toEqual([
      true,
      true,
      false,
    ])
  })
})
