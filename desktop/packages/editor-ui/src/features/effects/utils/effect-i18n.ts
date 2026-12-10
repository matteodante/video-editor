import type { TFunction } from 'i18next'
import type { GpuEffectDefinition } from '@/infrastructure/gpu-effects'

export function getEffectCategoryLabel(t: TFunction, category: string): string {
  return t(`effects.categories.${category}`, { defaultValue: category })
}

export function getEffectDefinitionName(t: TFunction, definition: GpuEffectDefinition): string {
  return t(`effects.names.${definition.id}`, { defaultValue: definition.name })
}

/** `effects.paramsFor.<effectId>.<key>` first, for params whose shared label is too generic. */
export function getEffectParamLabel(
  t: TFunction,
  definition: GpuEffectDefinition,
  paramKey: string,
): string {
  const fallback = definition.params[paramKey]?.label ?? paramKey
  return t([`effects.paramsFor.${definition.id}.${paramKey}`, `effects.params.${paramKey}`], {
    defaultValue: fallback,
  })
}

/** `effects.optionsFor.<effectId>.<value>` first, for values whose shared label means something else. */
export function getEffectOptionLabel(
  t: TFunction,
  definition: GpuEffectDefinition,
  _paramKey: string,
  option: { value: string; label: string },
): string {
  return t([`effects.optionsFor.${definition.id}.${option.value}`, `effects.options.${option.value}`], {
    defaultValue: option.label,
  })
}
