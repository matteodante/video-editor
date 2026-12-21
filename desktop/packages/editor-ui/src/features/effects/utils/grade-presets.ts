import { getGpuEffectDefaultParams, isColorGradeEffectType } from '@/infrastructure/gpu-effects'
import { replaceGradeInStack } from '@/shared/state/grade-clipboard'
import type { ItemEffect, VisualEffect } from '@/types/effects'
import type { EvaluatedItemAtFrame } from '@editor/host-bridge'
import { parseEffectAnimatableProperty, type ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { getResolvedGpuEffectForFrame } from './effect-keyframes'

type CreateId = () => string

function isGradePresetEffect(effect: VisualEffect): boolean {
  return effect.type === 'gpu-effect' && isColorGradeEffectType(effect.gpuEffectType)
}

export function hasGradePresetEffects(effects: readonly VisualEffect[]): boolean {
  return effects.some(isGradePresetEffect)
}

export async function snapshotGradeAtFrame(
  item: TimelineItem,
  animation: ItemKeyframes | undefined,
  frame: number,
  evaluate: (properties: string[], frame: number) => Promise<EvaluatedItemAtFrame | null>,
): Promise<VisualEffect[]> {
  const entries = (item.effects ?? []).filter((entry) => entry.enabled && isGradePresetEffect(entry.effect))
  const byId = new Map(entries.map((entry) => [entry.id, entry]))
  const targets = new Set([
    ...(animation?.properties ?? []).filter((lane) => lane.keyframes.length).map((lane) => lane.property),
    ...(animation?.expressions ?? []).filter((expr) => expr.enabled).map((expr) => expr.targetProperty),
    ...(animation?.propertyLinks ?? []).filter((link) => link.enabled).map((link) => link.targetProperty),
  ])
  const animated = [...targets].flatMap((property) => {
    const parsed = parseEffectAnimatableProperty(property)
    if (!parsed || byId.get(parsed.effectId)?.effect.gpuEffectType !== parsed.gpuEffectType) return []
    return [{ property, ...parsed }]
  })
  if (!animated.length) return entries.map((entry) => entry.effect)
  // Evaluate the whole grade once, at the composition frame, so easing comes from the session.
  const sample = await evaluate(animated.map(({ property }) => property), frame)
  return entries.map((entry) => {
    const params = { ...entry.effect.params }
    let fallback: VisualEffect | undefined
    for (const { property, effectId, paramKey } of animated) {
      if (effectId !== entry.id) continue
      const value = sample?.properties[property]
      if (typeof value === 'number' && Number.isFinite(value)) {
        params[paramKey] = value
        continue
      }
      // Imported effects can omit a default parameter even when it has a keyframe lane.
      fallback ??= getResolvedGpuEffectForFrame({
        ...entry,
        effect: {
          ...entry.effect,
          params: { ...getGpuEffectDefaultParams(entry.effect.gpuEffectType), ...entry.effect.params },
        },
      }, item, animation, frame)
      const localValue = fallback.params[paramKey]
      if (localValue !== undefined) params[paramKey] = localValue
    }
    return { ...entry.effect, params }
  })
}

export function applyGradePresetToEffectStack(
  currentEffects: readonly ItemEffect[] | undefined,
  presetEffects: readonly VisualEffect[],
  createId: CreateId = () => crypto.randomUUID(),
): ItemEffect[] {
  const grade = presetEffects.filter(isGradePresetEffect).map((effect) => ({ effect, enabled: true }))
  return replaceGradeInStack(currentEffects, grade, createId)
}
