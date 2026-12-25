import {
  isEffectAnimatableProperty,
  isPathVertexAnimatableProperty,
  parseEffectAnimatableProperty,
  type AnimatableProperty,
} from '@/types/keyframe'
import { getGpuEffect } from '@/infrastructure/gpu-effects'
import { LAYER_STYLE_KIND_LABELS, parseLayerStyleAnimatableProperty } from '@/types/layer-style'

function isLayerStyleProperty(property: AnimatableProperty): boolean {
  return parseLayerStyleAnimatableProperty(property) !== null
}

function isTextLane(property: AnimatableProperty): boolean {
  return property.startsWith('textSelector:') || property.startsWith('textAnimator:')
}

export interface PropertyAccordionGroup {
  id: string
  label: string
  properties: AnimatableProperty[]
}

const PROPERTY_GROUP_DEFINITIONS: Array<{
  id: string
  label: string
  properties: AnimatableProperty[]
}> = [
  {
    id: 'transform',
    label: 'Transform',
    properties: ['x', 'y', 'width', 'height', 'anchorX', 'anchorY', 'rotation'],
  },
  {
    id: 'transform3d',
    label: '3D Layer',
    properties: [
      'z',
      'scaleX',
      'scaleY',
      'scaleZ',
      'anchorZ',
      'rotationX',
      'rotationY',
      'rotationZ',
    ],
  },
  {
    id: 'composite',
    label: 'Composite',
    properties: ['opacity', 'cornerRadius'],
  },
  {
    id: 'textTypography',
    label: 'Text Typography',
    properties: ['textStyleScale', 'fontSize', 'lineHeight'],
  },
  {
    id: 'textBackground',
    label: 'Text Background',
    properties: ['textPadding', 'backgroundRadius'],
  },
  {
    id: 'textAppearance',
    label: 'Text Appearance',
    properties: ['textShadowOffsetX', 'textShadowOffsetY', 'textShadowBlur', 'strokeWidth'],
  },
  {
    id: 'crop',
    label: 'Crop',
    properties: ['cropLeft', 'cropRight', 'cropTop', 'cropBottom', 'cropSoftness'],
  },
  {
    id: 'audio',
    label: 'Audio',
    properties: ['volume'],
  },
  {
    id: 'timeRemap',
    label: 'Time Remap',
    properties: ['timeRemap'],
  },
  {
    id: 'shape',
    label: 'Shape',
    properties: [
      'trimPathStart',
      'trimPathEnd',
      'trimPathOffset',
      'taperStartWidth',
      'taperEndWidth',
      'taperStartLength',
      'taperEndLength',
    ],
  },
  {
    id: 'mask',
    label: 'Mask',
    properties: ['maskExpansion'],
  },
  {
    id: 'particles',
    label: 'Particles',
    properties: [
      'particleBirthRate',
      'particleLongevity',
      'particleVelocity',
      'particleGravity',
      'particleSize',
      'particleSeed',
    ],
  },
]

const CAMERA_GROUP_DEFINITIONS: typeof PROPERTY_GROUP_DEFINITIONS = [
  { id: 'cameraPosition', label: 'Camera Position', properties: ['x', 'y', 'z'] },
  {
    id: 'cameraTarget',
    label: 'Point of Interest',
    properties: ['pointOfInterestX', 'pointOfInterestY', 'pointOfInterestZ'],
  },
  {
    id: 'cameraRotation',
    label: 'Camera Rotation',
    properties: ['rotationX', 'rotationY', 'rotationZ'],
  },
  {
    id: 'cameraLens',
    label: 'Lens and Focus',
    properties: ['cameraZoom', 'cameraFocusDistance', 'cameraAperture', 'cameraBlurLevel'],
  },
]

const LIGHT_GROUP_DEFINITIONS: typeof PROPERTY_GROUP_DEFINITIONS = [
  {
    id: 'lightSettings',
    label: 'Light',
    properties: ['lightIntensity', 'lightConeAngle', 'lightConeFeather'],
  },
  { id: 'lightPosition', label: 'Light Position', properties: ['x', 'y', 'z'] },
  {
    id: 'lightTarget',
    label: 'Light Target',
    properties: ['lightTargetX', 'lightTargetY', 'lightTargetZ'],
  },
  {
    id: 'lightDirection',
    label: 'Light Direction',
    properties: ['lightDirectionX', 'lightDirectionY', 'lightDirectionZ'],
  },
]

export function getPropertyAccordionGroups(
  properties: readonly AnimatableProperty[],
): PropertyAccordionGroup[] {
  const remaining = new Set(properties)
  const groups: PropertyAccordionGroup[] = []

  // Cameras have zoom and lights have intensity: their x/y/z are not those of a layer.
  const definitions = remaining.has('cameraZoom')
    ? CAMERA_GROUP_DEFINITIONS
    : remaining.has('lightIntensity')
      ? LIGHT_GROUP_DEFINITIONS
      : PROPERTY_GROUP_DEFINITIONS
  for (const definition of definitions) {
    const groupedProperties = definition.properties.filter((property) => remaining.has(property))
    if (groupedProperties.length === 0) continue

    for (const property of groupedProperties) {
      remaining.delete(property)
    }

    groups.push({
      id: definition.id,
      label: definition.label,
      properties: groupedProperties,
    })
  }

  const otherProperties = properties.filter((property) => remaining.has(property))
  const pathProperties = otherProperties.filter((property) =>
    isPathVertexAnimatableProperty(property),
  )
  if (pathProperties.length > 0) {
    groups.push({
      id: 'pathGeometry',
      label: 'Path Geometry',
      properties: pathProperties,
    })
  }

  const layerStyleProperties = otherProperties.filter(isLayerStyleProperty)
  if (layerStyleProperties.length > 0) {
    groups.push({
      id: 'layerStyles',
      label: 'Layer Styles',
      properties: layerStyleProperties,
    })
  }

  const effectProperties = otherProperties.filter((property) =>
    isEffectAnimatableProperty(property),
  )
  if (effectProperties.length > 0) {
    groups.push({
      id: 'effects',
      label: 'Effects',
      properties: effectProperties,
    })
  }

  const textLanes = otherProperties.filter(isTextLane)
  if (textLanes.length > 0) {
    groups.push({ id: 'textAnimators', label: 'Text Animators', properties: textLanes })
  }

  const ungroupedProperties = otherProperties.filter(
    (property) =>
      !isTextLane(property) &&
      !isEffectAnimatableProperty(property) &&
      !isPathVertexAnimatableProperty(property) &&
      !isLayerStyleProperty(property),
  )
  if (ungroupedProperties.length > 0) {
    groups.push({
      id: 'other',
      label: 'Other',
      properties: ungroupedProperties,
    })
  }

  return groups
}

export function getPropertyDisplayGroups(
  properties: readonly AnimatableProperty[],
): PropertyAccordionGroup[] {
  const filterGroups = getPropertyAccordionGroups(properties)
  const displayGroups: PropertyAccordionGroup[] = []

  for (const group of filterGroups) {
    if (group.id === 'layerStyles') {
      displayGroups.push(...getLayerStyleDisplayGroups(group.properties))
      continue
    }
    if (group.id !== 'effects') {
      displayGroups.push(group)
      continue
    }

    const effectGroups = new Map<
      string,
      { gpuEffectType: string; properties: AnimatableProperty[] }
    >()
    for (const property of group.properties) {
      const parsed = parseEffectAnimatableProperty(property)
      if (!parsed) continue
      const existing = effectGroups.get(parsed.effectId)
      if (existing) {
        existing.properties.push(property)
      } else {
        effectGroups.set(parsed.effectId, {
          gpuEffectType: parsed.gpuEffectType,
          properties: [property],
        })
      }
    }

    const typeCounts = new Map<string, number>()
    for (const effectGroup of effectGroups.values()) {
      typeCounts.set(
        effectGroup.gpuEffectType,
        (typeCounts.get(effectGroup.gpuEffectType) ?? 0) + 1,
      )
    }
    const typeIndexes = new Map<string, number>()

    for (const [effectId, effectGroup] of effectGroups) {
      const typeIndex = (typeIndexes.get(effectGroup.gpuEffectType) ?? 0) + 1
      typeIndexes.set(effectGroup.gpuEffectType, typeIndex)
      const effectName = getGpuEffect(effectGroup.gpuEffectType)?.name ?? effectGroup.gpuEffectType
      displayGroups.push({
        id: `effect:${effectId}`,
        label:
          (typeCounts.get(effectGroup.gpuEffectType) ?? 0) > 1
            ? `${effectName} ${typeIndex}`
            : effectName,
        properties: effectGroup.properties,
      })
    }
  }

  return displayGroups
}

/** One group per style, id `layerStyle:<kind>:<styleId>`, in the order the lanes arrive. */
function getLayerStyleDisplayGroups(
  properties: readonly AnimatableProperty[],
): PropertyAccordionGroup[] {
  const groups = new Map<string, PropertyAccordionGroup>()
  for (const property of properties) {
    const parsed = parseLayerStyleAnimatableProperty(property)
    if (!parsed) continue
    const id = `layerStyle:${parsed.kind}:${parsed.styleId}`
    const group = groups.get(id)
    if (group) group.properties.push(property)
    else groups.set(id, { id, label: LAYER_STYLE_KIND_LABELS[parsed.kind], properties: [property] })
  }
  return [...groups.values()]
}
