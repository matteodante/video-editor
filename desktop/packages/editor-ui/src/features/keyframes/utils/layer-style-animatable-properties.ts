import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import {
  buildLayerStyleAnimatableProperty,
  getLayerStyleNumber,
  layerStyleNumberParams,
  parseLayerStyleAnimatableProperty,
} from '@/types/layer-style'
import type { TimelineItem } from '@/types/timeline'
import { getPropertyKeyframes, resolveKeyframedScalarValue } from './session-evaluation'

/** One lane per numeric param of each style on the item. */
export function getLayerStyleAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  return (item.layerStyles ?? []).flatMap((style) =>
    layerStyleNumberParams(style.kind).map((param) =>
      buildLayerStyleAnimatableProperty(style.kind, style.id, param),
    ),
  )
}

/** `timeRemap` is a lane only while a composition item has time remapping on. */
export function getTimeRemapAnimatableProperties(item: TimelineItem): AnimatableProperty[] {
  return item.type === 'composition' && item.timeRemap !== undefined ? ['timeRemap'] : []
}

/** The stored (unanimated) value of a `layerStyle:` or `timeRemap` lane, or `null` when absent. */
export function getLayerStylePropertyBaseValue(
  item: TimelineItem,
  property: AnimatableProperty,
): number | null {
  if (property === 'timeRemap') {
    return item.type === 'composition' ? (item.timeRemap ?? null) : null
  }
  const parsed = parseLayerStyleAnimatableProperty(property)
  if (!parsed) return null
  const style = item.layerStyles?.find(
    (candidate) => candidate.id === parsed.styleId && candidate.kind === parsed.kind,
  )
  return style ? getLayerStyleNumber(style, parsed.param) : null
}

/** What a control shows at `relativeFrame`: the keyframed value when the lane has keys. */
export function getScalarPropertyDisplayValue(
  itemKeyframes: ItemKeyframes | null | undefined,
  property: AnimatableProperty,
  relativeFrame: number,
  baseValue: number,
): number {
  return resolveKeyframedScalarValue(
    getPropertyKeyframes(itemKeyframes ?? undefined, property),
    relativeFrame,
    baseValue,
    { itemId: itemKeyframes?.itemId, property },
  )
}
