import type {
  AnimatableProperty,
  ItemKeyframes,
  TransformAnimatableProperty,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'

export type VectorAxis = 'x' | 'y'

export interface VectorPropertyProxy {
  property: VectorAnimatableProperty
  axis: VectorAxis
}

export interface VectorPropertyPair {
  property: VectorAnimatableProperty
  primary: TransformAnimatableProperty
  secondary: TransformAnimatableProperty
}

export const VECTOR_PROPERTY_PAIRS: readonly VectorPropertyPair[] = [
  { property: 'position', primary: 'x', secondary: 'y' },
  { property: 'scale', primary: 'width', secondary: 'height' },
  { property: 'anchor', primary: 'anchorX', secondary: 'anchorY' },
]

export function getVectorPropertyProxy(property: AnimatableProperty): VectorPropertyProxy | null {
  for (const pair of VECTOR_PROPERTY_PAIRS) {
    if (property === pair.primary) return { property: pair.property, axis: 'x' }
    if (property === pair.secondary) return { property: pair.property, axis: 'y' }
  }
  return null
}

export function toVectorScalePercent(value: number, baseValue: number): number {
  return Math.abs(baseValue) <= Number.EPSILON ? 100 : (value / baseValue) * 100
}

export function getStoredVectorKeyframeId(keyframeId: string, axis: VectorAxis): string {
  return axis === 'y' && keyframeId.endsWith(':y') ? keyframeId.slice(0, -2) : keyframeId
}

export function getEditorVectorKeyframeId(keyframeId: string, axis: VectorAxis): string {
  return axis === 'y' ? `${keyframeId}:y` : keyframeId
}

export function findStoredVectorKeyframe(
  itemKeyframes: ItemKeyframes | undefined,
  property: VectorAnimatableProperty,
  keyframeId: string,
): VectorKeyframe | undefined {
  return itemKeyframes?.vectorProperties
    ?.find((candidate) => candidate.property === property)
    ?.keyframes.find((keyframe) => keyframe.id === keyframeId)
}