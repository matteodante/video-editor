import { isNullLayer } from '@/shared/timeline/null-layer'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import { getEditorExtensions } from '@/extensions'
import type { TimelineItem } from '@/types/timeline'
import { getAnimatableEffectPropertiesForItem } from './effect-animatable-properties'
import {
  getLayerStyleAnimatablePropertiesForItem,
  getTimeRemapAnimatableProperties,
} from './layer-style-animatable-properties'
import { TEXT_ANIMATABLE_PROPERTIES } from './animated-text-item'
import { getPathVertexAnimatableProperties } from './path-animatable-properties'
import {
  getParticleAnimatablePropertiesForItem,
  getScene3dAnimatablePropertiesForItem,
} from './scene3d-animatable-properties'

const VISUAL_ANIMATABLE_PROPERTIES: AnimatableProperty[] = [
  'x',
  'y',
  'width',
  'height',
  'anchorX',
  'anchorY',
  'rotation',
  'opacity',
  'cornerRadius',
]

/** Text has no box to round: its background has its own `backgroundRadius`. */
const TEXT_BOX_ANIMATABLE_PROPERTIES = VISUAL_ANIMATABLE_PROPERTIES.filter(
  (property) => property !== 'cornerRadius',
)

const VIDEO_ANIMATABLE_PROPERTIES: AnimatableProperty[] = [
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
]

const AUDIO_ANIMATABLE_PROPERTIES: AnimatableProperty[] = ['volume']
const CONTROLLER_ANIMATABLE_PROPERTIES: AnimatableProperty[] = [
  'x',
  'y',
  'width',
  'height',
  'rotation',
]

/**
 * What the keyframe editors show for an item: its properties and any other lane the document has,
 * so that no animation an agent wrote stays out of sight.
 */
export function getKeyframeEditorProperties(
  item: TimelineItem,
  itemKeyframes: ItemKeyframes | undefined,
): AnimatableProperty[] {
  const known = getAnimatablePropertiesForItem(item)
  const listed = new Set<string>(known)
  const others = (itemKeyframes?.properties ?? [])
    .filter((lane) => lane.keyframes.length > 0 && !listed.has(lane.property))
    .map((lane) => lane.property)
    .filter((property) => !property.startsWith('control:'))
  return others.length > 0 ? [...known, ...others] : known
}

const TEXT_ANIMATOR_SCALAR_PROPERTIES = [
  'positionX',
  'positionY',
  'scaleX',
  'scaleY',
  'rotation',
  'skew',
  'skewAxis',
  'tracking',
  'opacity',
  'blur',
] as const

const RANGE_SELECTOR_PARAMS = [
  'start',
  'end',
  'offset',
  'smoothness',
  'easeHigh',
  'easeLow',
  'amount',
] as const

const WIGGLY_SELECTOR_PARAMS = [
  'maxAmount',
  'minAmount',
  'wigglesPerSecond',
  'correlation',
  'temporalPhase',
  'spatialPhase',
] as const

function getTextAnimatorAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  if (item.type !== 'text' || !item.textAnimators?.length) return []
  const props: AnimatableProperty[] = []
  for (const animator of item.textAnimators) {
    for (const prop of TEXT_ANIMATOR_SCALAR_PROPERTIES) {
      props.push(`textAnimator:${animator.id}:${prop}` as AnimatableProperty)
    }
    for (const selector of animator.selectors) {
      const params =
        selector.type === 'range' ? RANGE_SELECTOR_PARAMS : WIGGLY_SELECTOR_PARAMS
      for (const param of params) {
        props.push(`textSelector:${animator.id}:${selector.id}:${param}` as AnimatableProperty)
      }
    }
  }
  return props
}

export function getAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  const styleAndEffectProperties = [
    ...getScene3dAnimatablePropertiesForItem(item),
    ...getParticleAnimatablePropertiesForItem(item),
    ...getLayerStyleAnimatablePropertiesForItem(item),
    ...getAnimatableEffectPropertiesForItem(item),
  ]

  if (isNullLayer(item)) {
    return [
      ...CONTROLLER_ANIMATABLE_PROPERTIES,
      ...getScene3dAnimatablePropertiesForItem(item),
      ...getParticleAnimatablePropertiesForItem(item),
    ]
  }
  switch (item.type) {
    case 'audio':
      return [...AUDIO_ANIMATABLE_PROPERTIES, ...getAnimatableEffectPropertiesForItem(item)]
    case 'video': {
      const animExt = getEditorExtensions().animatableProperties
      const extraProps =
        animExt?.offersExtraProperties?.(item) && animExt.extraVideoProperties
          ? (animExt.extraVideoProperties as AnimatableProperty[])
          : []
      return [
        ...VISUAL_ANIMATABLE_PROPERTIES,
        ...VIDEO_ANIMATABLE_PROPERTIES,
        ...extraProps,
        ...AUDIO_ANIMATABLE_PROPERTIES,
        ...styleAndEffectProperties,
      ]
    }
    case 'composition':
      return [
        ...VISUAL_ANIMATABLE_PROPERTIES,
        ...VIDEO_ANIMATABLE_PROPERTIES,
        ...AUDIO_ANIMATABLE_PROPERTIES,
        ...getTimeRemapAnimatableProperties(item),
        ...styleAndEffectProperties,
      ]
    case 'text':
      return [
        ...TEXT_BOX_ANIMATABLE_PROPERTIES,
        ...VIDEO_ANIMATABLE_PROPERTIES,
        ...TEXT_ANIMATABLE_PROPERTIES,
        ...getTextAnimatorAnimatablePropertiesForItem(item),
        ...styleAndEffectProperties,
      ]
    case 'shape':
      return [
        ...VISUAL_ANIMATABLE_PROPERTIES,
        ...(item.isMask ? [] : VIDEO_ANIMATABLE_PROPERTIES),
        'trimPathStart',
        'trimPathEnd',
        'trimPathOffset',
        'taperStartWidth',
        'taperEndWidth',
        'taperStartLength',
        'taperEndLength',
        ...(item.isMask ? (['maskExpansion'] as const) : []),
        ...(item.shapeType === 'path'
          ? getPathVertexAnimatableProperties(item.pathVertices)
          : []),
        ...styleAndEffectProperties,
      ]
    default:
      return [
        ...(item.type === 'subtitle'
          ? TEXT_BOX_ANIMATABLE_PROPERTIES
          : VISUAL_ANIMATABLE_PROPERTIES),
        ...(item.type === 'image' ? VIDEO_ANIMATABLE_PROPERTIES : []),
        ...styleAndEffectProperties,
      ]
  }
}
