import { getMappedSelectionEffectEntry } from '@/types/effects'
import {
  buildEffectAnimatableProperty,
  parseEffectAnimatableProperty,
  type AnimatableProperty,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'

/** Whether the property names a part of the clip, which has an id of its own on each clip. */
export function isPartProperty(property: AnimatableProperty): boolean {
  return /^(effect|textAnimator|textSelector):/.test(property)
}

const animatorsOf = (item: TimelineItem | undefined) =>
  item?.type === 'text' ? item.textAnimators : undefined

/**
 * `property` of the first selected clip as `item` names it: the same effect, text animator or
 * selector, in the same place. Null when `item` has none there.
 */
export function propertyOnItem(
  item: TimelineItem | undefined,
  first: TimelineItem | undefined,
  property: AnimatableProperty,
): AnimatableProperty | null {
  if (!isPartProperty(property)) return property
  const effect = parseEffectAnimatableProperty(property)
  if (effect) {
    const own = getMappedSelectionEffectEntry(first?.effects, item?.effects, effect.effectId)
    return own && buildEffectAnimatableProperty(effect.gpuEffectType, own.id, effect.paramKey)
  }
  const [kind, animatorId, ...rest] = property.split(':')
  const index = animatorsOf(first)?.findIndex(({ id }) => id === animatorId) ?? -1
  const shown = animatorsOf(first)?.[index]
  const own = animatorsOf(item)?.[index]
  if (!shown || !own) return null
  if (kind === 'textAnimator') return `textAnimator:${own.id}:${rest.join(':')}`
  const [selectorId, ...param] = rest
  const place = shown.selectors.findIndex(({ id }) => id === selectorId)
  const selector = own.selectors[place]
  if (!selector || selector.type !== shown.selectors[place]?.type) return null
  return `textSelector:${own.id}:${selector.id}:${param.join(':')}`
}
