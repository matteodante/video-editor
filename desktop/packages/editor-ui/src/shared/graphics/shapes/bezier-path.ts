import type { MaskVertex } from '@/types/masks'

type Point = [number, number]

export function reversePathVertices(vertices: MaskVertex[]): MaskVertex[] {
  return [...vertices].reverse().map((vertex) => ({
    ...vertex,
    position: [...vertex.position] as Point,
    inHandle: [...vertex.outHandle] as Point,
    outHandle: [...vertex.inHandle] as Point,
  }))
}

export function rotateClosedPathStart(vertices: MaskVertex[], firstIndex: number): MaskVertex[] {
  if (vertices.length === 0) return []
  const normalizedIndex = ((firstIndex % vertices.length) + vertices.length) % vertices.length
  return [...vertices.slice(normalizedIndex), ...vertices.slice(0, normalizedIndex)]
}
