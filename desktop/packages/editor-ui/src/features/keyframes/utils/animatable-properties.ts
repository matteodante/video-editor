import type { AnimatableProperty } from '@/types/keyframe'
import { getEditorExtensions } from '@/extensions'
import type { TimelineItem } from '@/types/timeline'
import { getAnimatableEffectPropertiesForItem } from './effect-animatable-properties'
import {
  getLayerStyleAnimatablePropertiesForItem,
  getTimeRemapAnimatableProperties,
} from './layer-style-animatable-properties'
import { TEXT_ANIMATABLE_PROPERTIES } from './animated-text-item'
import { getPathVertexAnimatableProperties } from './path-animatable-properties'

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

export function getAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  const styleAndEffectProperties = [
    ...getLayerStyleAnimatablePropertiesForItem(item),
    ...getAnimatableEffectPropertiesForItem(item),
  ]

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
    case 'controller':
      return CONTROLLER_ANIMATABLE_PROPERTIES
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
