import type {
  AnimatableProperty,
  ItemKeyframes,
  Keyframe,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'
import { resolveVectorTemporalBezier } from '@/features/timeline/deps/keyframes'
import { getDirectPropertyLinks } from '@/types/keyframe'

export function hasEditableKeyframes(itemKeyframes: ItemKeyframes | null | undefined): boolean {
  if (!itemKeyframes) return false

  return (
    itemKeyframes.properties.some((entry) => entry.keyframes.length > 0) ||
    (itemKeyframes.vectorProperties ?? []).some((entry) => entry.keyframes.length > 0)
  )
}

function scalarTimingsMatch(first: readonly Keyframe[], second: readonly Keyframe[]): boolean {
  if (first.length !== second.length) return false
  return first.every(
    (keyframe, index) =>
      keyframe.frame === second[index]?.frame &&
      keyframe.easing === second[index]?.easing &&
      JSON.stringify(keyframe.easingConfig ?? null) ===
        JSON.stringify(second[index]?.easingConfig ?? null),
  )
}

export function shouldShowSeparatedPosition(
  itemKeyframes: ItemKeyframes | null | undefined,
): boolean {
  if (!itemKeyframes) return false
  if (itemKeyframes.separatedVectorProperties?.includes('position')) return true

  if (
    getDirectPropertyLinks(itemKeyframes).some(
      (link) => link.targetProperty === 'x' || link.targetProperty === 'y',
    ) ||
    itemKeyframes.expressions?.some(
      (expression) =>
        expression.type === 'expression' &&
        (expression.targetProperty === 'x' || expression.targetProperty === 'y'),
    )
  ) {
    return true
  }

  const x =
    itemKeyframes.properties.find((property) => property.property === 'x')?.keyframes ?? []
  const y =
    itemKeyframes.properties.find((property) => property.property === 'y')?.keyframes ?? []
  if (x.length === 0 || y.length === 0) return false
  return !scalarTimingsMatch(x, y)
}

export function isVectorPropertySeparated(
  itemKeyframes: ItemKeyframes | null | undefined,
  property: VectorAnimatableProperty,
): boolean {
  if (property === 'position') return shouldShowSeparatedPosition(itemKeyframes)
  return itemKeyframes?.separatedVectorProperties?.includes(property) ?? false
}

export function resolveEditorScalarLane(
  itemKeyframes: ItemKeyframes | null | undefined,
  vectorProperty: VectorAnimatableProperty,
  scalarProperty: AnimatableProperty,
  axis: 'x' | 'y',
  vectorKeyframes: readonly VectorKeyframe[],
  fps: number = 30,
): Keyframe[] {
  if (isVectorPropertySeparated(itemKeyframes, vectorProperty)) {
    return (
      itemKeyframes?.properties.find((property) => property.property === scalarProperty)
        ?.keyframes ?? []
    )
  }

  const sorted = vectorKeyframes.toSorted((left, right) => left.frame - right.frame)
  return sorted.map((keyframe, index) => {
    const next = sorted[index + 1]
    const temporalBezier = next ? resolveVectorTemporalBezier(keyframe, next, fps) : null
    return {
      ...keyframe,
      id: axis === 'y' ? `${keyframe.id}:y` : keyframe.id,
      value: keyframe.value[axis],
      ...(temporalBezier
        ? {
            easing: 'cubic-bezier' as const,
            easingConfig: { type: 'cubic-bezier' as const, bezier: temporalBezier },
          }
        : {}),
      spatial: undefined,
      temporalEase: undefined,
    }
  })
}
