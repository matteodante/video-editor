import {
  cloneVectorKeyframe,
  parseEffectAnimatableProperty,
  type AnimatableProperty,
  type ItemKeyframes,
} from '@/types/keyframe'
import type { VisualEffect } from '@/types/effects'
import type { TimelineItem } from '@/types/timeline'
import type { MotionModifier } from '@/types/motion'
import { cloneMotionAnimationLayer } from './motion-layer-eval'
import type { TextMotionSpec } from '@/types/text-motion'
import type {
  AnimationPreset,
  AnimationPresetProperty,
  AnimationPresetVectorProperty,
} from '@/_legacy/infrastructure/storage'
import { getAnimatablePropertiesForItem } from './animatable-properties'

export interface CapturedAnimation {
  sourceItemType: TimelineItem['type']
  properties: AnimationPresetProperty[]
  vectorProperties?: AnimationPresetVectorProperty[]
  effects: VisualEffect[]
  motionModifiers?: MotionModifier[]
  motionLayers?: import('@/types/motion').MotionAnimationLayer[]
  textMotion?: TextMotionSpec
  sourceDurationInFrames: number
}

function cloneMotionModifier(modifier: MotionModifier): MotionModifier {
  return {
    ...modifier,
    ...(modifier.channelGains && { channelGains: { ...modifier.channelGains } }),
  }
}

function cloneTextMotion(spec: TextMotionSpec): TextMotionSpec {
  return {
    ...(spec.in && { in: { ...spec.in } }),
    ...(spec.out && { out: { ...spec.out } }),
    ...(spec.loop && { loop: { ...spec.loop } }),
  }
}

export type PresetIncompatibilityReason = 'type-mismatch' | 'missing-property'

export interface PresetCompatibility {
  compatible: boolean
  reason?: PresetIncompatibilityReason
}

export function captureAnimationFromItem(
  item: TimelineItem,
  itemKeyframes: ItemKeyframes | undefined,
): CapturedAnimation | null {
  const animated = (itemKeyframes?.properties ?? []).filter(
    (property) => property.keyframes.length > 0,
  )
  const animatedVectors = (itemKeyframes?.vectorProperties ?? []).filter(
    (property) => property.keyframes.length > 0,
  )
  const motionModifiers = (item.motionModifiers ?? [])
    .filter((modifier) => modifier.enabled && modifier.amplitude > 0)
    .map(cloneMotionModifier)
  const motionLayers = (item.motionLayers ?? [])
    .filter((layer) => layer.enabled && layer.tracks.length > 0)
    .map((layer) => cloneMotionAnimationLayer(layer))
  const textMotion = item.type === 'text' && item.textMotion ? cloneTextMotion(item.textMotion) : undefined
  if (
    animated.length === 0 &&
    animatedVectors.length === 0 &&
    motionModifiers.length === 0 &&
    motionLayers.length === 0 &&
    !textMotion
  ) {
    return null
  }

  const animatedFrames = [
    ...animated.flatMap((property) => property.keyframes.map((keyframe) => keyframe.frame)),
    ...animatedVectors.flatMap((property) =>
      property.keyframes.map((keyframe) => keyframe.frame),
    ),
  ]
  const minFrame = animatedFrames.length > 0 ? Math.min(...animatedFrames) : 0

  const properties: AnimationPresetProperty[] = animated.map((property) => ({
    property: property.property,
    keyframes: property.keyframes
      .toSorted((a, b) => a.frame - b.frame)
      .map((keyframe) => ({
        id: keyframe.id,
        frame: keyframe.frame - minFrame,
        value: keyframe.value,
        easing: keyframe.easing,
        easingConfig: keyframe.easingConfig,
      })),
  }))
  const vectorProperties: AnimationPresetVectorProperty[] = animatedVectors.map((property) => ({
    property: property.property,
    keyframes: property.keyframes
      .toSorted((left, right) => left.frame - right.frame)
      .map((keyframe) => {
        const cloned = cloneVectorKeyframe(keyframe, { frame: keyframe.frame - minFrame })
        delete cloned.source
        return cloned
      }),
  }))

  const effects: VisualEffect[] = []
  const seenTypes = new Set<string>()
  for (const property of animated) {
    const parsed = parseEffectAnimatableProperty(property.property)
    if (!parsed) continue
    if (seenTypes.has(parsed.gpuEffectType)) continue
    const entry = item.effects?.find((effect) => effect.id === parsed.effectId)
    if (entry) {
      effects.push(entry.effect)
      seenTypes.add(parsed.gpuEffectType)
    }
  }

  return {
    sourceItemType: item.type,
    properties,
    ...(vectorProperties.length > 0 && { vectorProperties }),
    effects,
    ...(motionModifiers.length > 0 && { motionModifiers }),
    ...(motionLayers.length > 0 && { motionLayers }),
    ...(textMotion && { textMotion }),
    sourceDurationInFrames: item.durationInFrames,
  }
}

export function getPresetCompatibility(
  preset: Pick<AnimationPreset, 'sourceItemType' | 'properties' | 'vectorProperties'>,
  targetItem: TimelineItem,
): PresetCompatibility {
  if (preset.sourceItemType !== targetItem.type) {
    return { compatible: false, reason: 'type-mismatch' }
  }

  const available = new Set<AnimatableProperty>(getAnimatablePropertiesForItem(targetItem))
  for (const property of preset.properties) {
    if (parseEffectAnimatableProperty(property.property)) {
      continue
    }
    if (!available.has(property.property)) {
      return { compatible: false, reason: 'missing-property' }
    }
  }

  for (const property of preset.vectorProperties ?? []) {
    const requiredProperties =
      property.property === 'position'
        ? (['x', 'y'] as const)
        : property.property === 'scale'
          ? (['width', 'height'] as const)
          : (['anchorX', 'anchorY'] as const)
    if (!requiredProperties.every((required) => available.has(required))) {
      return { compatible: false, reason: 'missing-property' }
    }
  }

  return { compatible: true }
}
