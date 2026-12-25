import type { AnimatableProperty, CropAnimatableProperty } from '@/types/keyframe'
import { getEditorExtensions } from '@/extensions'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import { getSourceDimensions, resolveTransform } from '../deps/composition-runtime-contract'
import { getCropPropertyValue } from './animated-crop-resolver'
import { getEffectPropertyBaseValue } from './effect-animatable-properties'
import { getLayerStylePropertyBaseValue } from './layer-style-animatable-properties'
import {
  getShapeAnimatableBaseValue,
  isShapeAnimatableProperty,
} from './shape-animatable-properties'
import { getTextAnimatableBaseValue, isTextAnimatableProperty } from './animated-text-item'
import {
  getPathVertexPropertyValue,
  isPathVertexAnimatableProperty,
} from './path-animatable-properties'
import {
  getParticlePropertyBaseValue,
  getScene3dPropertyBaseValue,
} from './scene3d-animatable-properties'
import { getTextLaneBaseValue } from './text-lane-properties'

function isCropAnimatableProperty(property: AnimatableProperty): property is CropAnimatableProperty {
  return (
    property === 'cropLeft' ||
    property === 'cropRight' ||
    property === 'cropTop' ||
    property === 'cropBottom' ||
    property === 'cropSoftness'
  )
}

function getItemSpecificBaseValue(
  item: TimelineItem,
  property: AnimatableProperty,
): number | undefined {
  if (property === 'volume') return item.volume ?? 0
  const layer3dValue = getScene3dPropertyBaseValue(item, property)
  if (layer3dValue !== undefined) return layer3dValue
  const particleValue = getParticlePropertyBaseValue(item, property)
  if (particleValue !== undefined) return particleValue
  if (property.startsWith('text') && property.includes(':')) {
    return getTextLaneBaseValue(item, property)
  }
  if (item.type === 'text' && isTextAnimatableProperty(property)) {
    return getTextAnimatableBaseValue(item, property)
  }
  if (item.type === 'shape' && isShapeAnimatableProperty(property)) {
    return getShapeAnimatableBaseValue(item, property)
  }
  if (item.type === 'shape' && isPathVertexAnimatableProperty(property)) {
    return getPathVertexPropertyValue(item.pathVertices, property)
  }
  return undefined
}

export function getAnimatablePropertyBaseValue(
  item: TimelineItem,
  property: AnimatableProperty,
  canvas: CanvasSettings,
): number {
  if (property.startsWith('effect:')) {
    return getEffectPropertyBaseValue(item, property) ?? 0
  }
  if (property === 'timeRemap' || property.startsWith('layerStyle:')) {
    return getLayerStylePropertyBaseValue(item, property) ?? 0
  }
  const animExt = getEditorExtensions().animatableProperties
  if (animExt?.isExtraProperty?.(property)) {
    return animExt.getExtraBaseValue?.(item, property) ?? 0
  }

  const itemSpecificValue = getItemSpecificBaseValue(item, property)
  if (itemSpecificValue !== undefined) return itemSpecificValue

  if (isCropAnimatableProperty(property)) {
    const sourceDimensions = getSourceDimensions(item)
    return getCropPropertyValue(item.crop, property, {
      width: Math.max(1, sourceDimensions?.width ?? item.transform?.width ?? canvas.width),
      height: Math.max(1, sourceDimensions?.height ?? item.transform?.height ?? canvas.height),
    })
  }

  const resolved = resolveTransform(item, canvas, getSourceDimensions(item))
  const value = resolved[property as keyof typeof resolved]
  return typeof value === 'number' ? value : 0
}
