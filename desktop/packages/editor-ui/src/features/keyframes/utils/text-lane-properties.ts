import type { AnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'

/** The stored value under a `textSelector:` or `textAnimator:` lane. */
export function getTextLaneBaseValue(item: TimelineItem, property: AnimatableProperty): number {
  if (item.type !== 'text') return 0
  const [kind, animatorId, ...rest] = property.split(':')
  const animator = item.textAnimators?.find((entry) => entry.id === animatorId)
  const holder =
    kind === 'textSelector'
      ? animator?.selectors.find((entry) => entry.id === rest[0])
      : animator?.properties
  const name = rest.at(-1) ?? ''
  const values = holder as Record<string, unknown> | undefined
  // Two lanes share one stored pair: `positionX` is the first of `position`.
  const [, pair, axis] = /^(position|scale)([XY])$/.exec(name) ?? []
  const value = pair ? (values?.[pair] as number[] | undefined)?.[axis === 'X' ? 0 : 1] : values?.[name]
  if (typeof value === 'number') return value
  return kind === 'textAnimator' && (pair === 'scale' || name === 'opacity') ? 100 : 0
}
