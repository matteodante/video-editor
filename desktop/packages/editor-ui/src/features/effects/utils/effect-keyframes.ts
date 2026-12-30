import { getGpuEffect } from '@/infrastructure/gpu-effects'
import {
  colorStringToKeyframeValue,
} from '@/features/effects/deps/keyframes-contract'
import { buildEffectAnimatableProperty, type AnimatableProperty } from '@/types/keyframe'
import type { ItemEffect } from '@/types/effects'
export { getResolvedGpuEffectForFrame } from '@/features/effects/deps/keyframes-contract'

function isKeyframableEffectParamType(type: string): boolean {
  return type === 'number' || type === 'color'
}

export function getGpuEffectKeyframeProperty(
  entry: ItemEffect,
  paramKey: string,
): AnimatableProperty | null {
  if (entry.effect.type !== 'gpu-effect') return null
  const definition = getGpuEffect(entry.effect.gpuEffectType)
  const param = definition?.params[paramKey]
  if (!definition || !param || !isKeyframableEffectParamType(param.type) || !param.animatable) {
    return null
  }
  return buildEffectAnimatableProperty(entry.effect.gpuEffectType, entry.id, paramKey)
}

export function getGpuEffectKeyframeValue(
  entry: ItemEffect,
  paramKey: string,
  value: number | boolean | string,
): number | null {
  if (entry.effect.type !== 'gpu-effect') return null
  const definition = getGpuEffect(entry.effect.gpuEffectType)
  const param = definition?.params[paramKey]
  if (!definition || !param?.animatable) return null

  if (param.type === 'number' && typeof value === 'number') {
    return value
  }

  if (param.type === 'color' && typeof value === 'string') {
    return colorStringToKeyframeValue(value)
  }

  return null
}
