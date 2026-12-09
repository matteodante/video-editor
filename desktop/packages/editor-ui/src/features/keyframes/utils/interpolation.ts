import type { Keyframe, ItemKeyframes, AnimatableProperty } from '@/types/keyframe'
import { applyEasing, applyEasingConfig } from '@/shared/utils/easing'

function interpolateBetweenKeyframes(prevKf: Keyframe, nextKf: Keyframe, frame: number): number {
  const frameRange = nextKf.frame - prevKf.frame
  if (frameRange <= 0) return prevKf.value

  const progress = (frame - prevKf.frame) / frameRange

  const easedProgress = prevKf.easingConfig
    ? applyEasingConfig(progress, prevKf.easingConfig)
    : applyEasing(progress, prevKf.easing)

  return prevKf.value + (nextKf.value - prevKf.value) * easedProgress
}

export function interpolatePropertyValue(
  keyframes: Keyframe[],
  frame: number,
  baseValue: number,
): number {
  if (keyframes.length === 0) return baseValue

  const firstKf = keyframes[0]!

  if (keyframes.length === 1) return firstKf.value

  if (frame <= firstKf.frame) return firstKf.value

  const lastKf = keyframes[keyframes.length - 1]!
  if (frame >= lastKf.frame) return lastKf.value

  for (let i = 0; i < keyframes.length - 1; i++) {
    const prevKf = keyframes[i]!
    const nextKf = keyframes[i + 1]!

    if (prevKf.frame <= frame && nextKf.frame > frame) {
      return interpolateBetweenKeyframes(prevKf, nextKf, frame)
    }
  }

  return baseValue
}

export function getPropertyKeyframes(
  itemKeyframes: ItemKeyframes | undefined,
  property: AnimatableProperty,
): Keyframe[] {
  if (!itemKeyframes) return []

  const propKeyframes = itemKeyframes.properties.find((p) => p.property === property)
  return propKeyframes?.keyframes ?? []
}
