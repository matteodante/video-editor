import { describe, expect, it } from 'vitest'
import { compositionHas3d, isLayer3d } from './composition-3d'

const flat = { type: 'text' }
const deep = { type: 'text', transform3d: { is3d: true } }
const nested = (compositionId: string, collapseTransformations?: boolean) => ({
  type: 'composition',
  compositionId,
  collapseTransformations,
})

describe('compositionHas3d', () => {
  it('finds a 3D layer or a model, not a flat layer or a 3D null', () => {
    const has3d = (item: unknown) => compositionHas3d([{ id: 'a', items: [flat, item] }], 'a')
    expect(has3d(deep)).toBe(true)
    expect(has3d({ type: 'gltf' })).toBe(true)
    expect(has3d({ type: 'text', transform3d: { is3d: false } })).toBe(false)
    expect(has3d({ type: 'null', transform3d: { is3d: true } })).toBe(false)
  })

  it('looks inside a nested composition only when that one is collapsed', () => {
    const has3d = (collapsed: boolean) =>
      compositionHas3d(
        [
          { id: 'a', items: [nested('b', collapsed)] },
          { id: 'b', items: [deep] },
        ],
        'a',
      )
    expect(has3d(true)).toBe(true)
    expect(has3d(false)).toBe(false)
  })

  it('ends on a missing composition and on one that holds itself', () => {
    expect(compositionHas3d([], 'a')).toBe(false)
    expect(compositionHas3d([{ id: 'a', items: [nested('a', true)] }], 'a')).toBe(false)
  })
})

describe('isLayer3d', () => {
  it('reads a transform without `is3d` as 3D, like the engine', () => {
    expect(isLayer3d({ transform3d: { position: [0, 0, 10] } })).toBe(true)
    expect(isLayer3d({ transform3d: { is3d: false } })).toBe(false)
    expect(isLayer3d({})).toBe(false)
  })
})
