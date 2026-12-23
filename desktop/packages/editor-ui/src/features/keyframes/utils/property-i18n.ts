import type { TFunction } from 'i18next'
import {
  PROPERTY_LABELS,
  isBuiltInAnimatableProperty,
  isPathVertexAnimatableProperty,
  parseEffectAnimatableProperty,
  type AnimatableProperty,
} from '@/types/keyframe'
import { getGpuEffect } from '@/infrastructure/gpu-effects'
import {
  LAYER_STYLE_KIND_LABELS,
  LAYER_STYLE_NUMBER_LABELS,
  isLayerStyleKind,
  parseLayerStyleAnimatableProperty,
  type LayerStyleKind,
  type LayerStyleNumberParam,
} from '@/types/layer-style'

const TIME_REMAP_LABEL = 'Time Remap'

function layerStyleKindLabel(t: TFunction, kind: LayerStyleKind): string {
  return t(`layerStyles.kinds.${kind}`, { defaultValue: LAYER_STYLE_KIND_LABELS[kind] })
}

function layerStyleParamLabel(t: TFunction, param: LayerStyleNumberParam): string {
  return t(`layerStyles.fields.${param}`, { defaultValue: LAYER_STYLE_NUMBER_LABELS[param] })
}

/** Labels for the `layerStyle:` and `timeRemap` lanes; `null` for any other property. */
function getLayerLaneLabel(t: TFunction, property: string, withKind: boolean): string | null {
  if (property === 'timeRemap') return t('timeRemap.title', { defaultValue: TIME_REMAP_LABEL })
  const parsed = parseLayerStyleAnimatableProperty(property)
  if (!parsed) return null
  const paramLabel = layerStyleParamLabel(t, parsed.param)
  return withKind ? `${layerStyleKindLabel(t, parsed.kind)}: ${paramLabel}` : paramLabel
}

/** `textSelector:<animator>:<selector>:<param>` and `textAnimator:<animator>:<property>`. */
function getTextLaneLabel(t: TFunction, property: string): string | null {
  const [kind, , ...rest] = property.split(':')
  const param = rest.at(-1)
  if (!param) return null
  if (kind === 'textSelector') {
    return `${t('textAnimator.selectorsHeading')}: ${t(`textAnimator.selector.${param}`)}`
  }
  return kind === 'textAnimator' ? t(`textAnimator.properties.${param}`) : null
}

export function getKeyframePropertyLabel(t: TFunction, property: AnimatableProperty): string {
  if (isBuiltInAnimatableProperty(property)) {
    return t(`keyframes.properties.${property}`, { defaultValue: PROPERTY_LABELS[property] })
  }
  if (isPathVertexAnimatableProperty(property)) return PROPERTY_LABELS[property] ?? property
  const layerLaneLabel = getLayerLaneLabel(t, property, true)
  if (layerLaneLabel) return layerLaneLabel
  const textLaneLabel = getTextLaneLabel(t, property)
  if (textLaneLabel) return textLaneLabel

  const parsed = parseEffectAnimatableProperty(property)
  if (!parsed) {
    return property
  }

  const definition = getGpuEffect(parsed.gpuEffectType)
  const param = definition?.params[parsed.paramKey]
  if (definition && param) {
    const effectName = t(`effects.names.${definition.id}`, { defaultValue: definition.name })
    return `${effectName}: ${effectParamLabel(t, definition.id, parsed.paramKey, param.label)}`
  }

  return parsed.paramKey
}

function effectParamLabel(t: TFunction, effectId: string, paramKey: string, fallback: string): string {
  return t([`effects.paramsFor.${effectId}.${paramKey}`, `effects.params.${paramKey}`], {
    defaultValue: fallback,
  })
}

export function getKeyframePropertyShortLabel(t: TFunction, property: AnimatableProperty): string {
  if (isBuiltInAnimatableProperty(property)) {
    return t(`keyframes.properties.${property}`, { defaultValue: PROPERTY_LABELS[property] })
  }
  if (isPathVertexAnimatableProperty(property)) return PROPERTY_LABELS[property] ?? property
  const layerLaneLabel = getLayerLaneLabel(t, property, false)
  if (layerLaneLabel) return layerLaneLabel
  const textLaneLabel = getTextLaneLabel(t, property)
  if (textLaneLabel) return textLaneLabel

  const parsed = parseEffectAnimatableProperty(property)
  if (!parsed) return property

  const param = getGpuEffect(parsed.gpuEffectType)?.params[parsed.paramKey]
  return param ? effectParamLabel(t, parsed.gpuEffectType, parsed.paramKey, param.label) : parsed.paramKey
}

/** Group headers; a per-style group (`layerStyle:<kind>:<styleId>`) shows the style's kind. */
export function getKeyframeGroupLabel(t: TFunction, groupId: string, fallback: string): string {
  const [prefix, kind] = groupId.split(':')
  if (prefix === 'layerStyle' && isLayerStyleKind(kind)) return layerStyleKindLabel(t, kind)
  return t(`keyframes.groups.${groupId}`, { defaultValue: fallback })
}
