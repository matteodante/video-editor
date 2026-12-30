import { getScrubMultiplier, type ScrubModifiers } from '@/shared/ui/property-controls/use-property-drag'
import type { AnimatableProperty } from '@/types/keyframe'
import {
  getPropertyValueLimits,
  PROPERTY_VALUE_RANGES,
} from '@/features/keyframes/property-value-ranges'

interface PropertyValueScrubOptions extends ScrubModifiers {
  startValue: number
  deltaX: number
  decimals: number
  step?: number
  min?: number
  max?: number
}

export function getScrubbedPropertyValue({
  startValue,
  deltaX,
  decimals,
  step = 10 ** -decimals,
  min = -Infinity,
  max = Infinity,
  ...modifiers
}: PropertyValueScrubOptions): { value: number; display: string } {
  const modifier = getScrubMultiplier(modifiers)
  const precision = Math.min(8, decimals + (modifier < 1 ? 1 : 0))
  const unclamped = startValue + deltaX * step * modifier
  const clamped = Math.max(min, Math.min(max, unclamped))
  const value = Number(clamped.toFixed(precision))

  return { value, display: value.toFixed(precision) }
}

export interface ValueScrubPointer {
  property: AnimatableProperty
  pointerId: number
}

export function matchesValueScrubPointer<T extends ValueScrubPointer>(
  scrub: T | null,
  event: { pointerId: number },
  property: AnimatableProperty,
): scrub is T {
  return scrub !== null && scrub.pointerId === event.pointerId && scrub.property === property
}

export function getPropertyScrubbedValue(
  property: AnimatableProperty,
  startValue: number,
  deltaX: number,
  modifiers: ScrubModifiers,
): { value: number; display: string } {
  const limits = getPropertyValueLimits(property)
  return getScrubbedPropertyValue({
    startValue,
    deltaX,
    decimals: PROPERTY_VALUE_RANGES[property]?.decimals ?? 2,
    min: limits?.min,
    max: limits?.max,
    shiftKey: modifiers.shiftKey,
    altKey: modifiers.altKey,
    ctrlKey: modifiers.ctrlKey,
    metaKey: modifiers.metaKey,
  })
}
