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
  const value = (holder as Record<string, unknown> | undefined)?.[rest.at(-1) ?? '']
  return typeof value === 'number' ? value : 0
}
