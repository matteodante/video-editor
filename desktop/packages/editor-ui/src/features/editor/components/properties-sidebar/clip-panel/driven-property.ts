import { getDirectPropertyLinks, type AnimatableProperty, type ItemKeyframes } from '@/types/keyframe'

/** Whether keyframes, a link or an expression decide the value, instead of the stored one. */
export function isPropertyDriven(
  itemKeyframes: ItemKeyframes | null | undefined,
  property: AnimatableProperty,
): boolean {
  if (!itemKeyframes) return false
  return (
    itemKeyframes.properties.some((lane) => lane.property === property && lane.keyframes.length > 0) ||
    getDirectPropertyLinks(itemKeyframes).some((link) => link.enabled && link.targetProperty === property) ||
    (itemKeyframes.expressions ?? []).some((entry) => entry.enabled && entry.targetProperty === property)
  )
}
