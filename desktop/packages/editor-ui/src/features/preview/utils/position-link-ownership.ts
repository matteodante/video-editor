import { getDirectPropertyLinks, type DirectPropertyLink, type ItemKeyframes } from '@/types/keyframe'

const POSITION_LINK_TARGETS = new Set<DirectPropertyLink['targetProperty']>([
  'position',
  'x',
  'y',
])

export function getPositionLinkOwner(
  itemKeyframes: Pick<ItemKeyframes, 'propertyLinks' | 'expressions'> | undefined,
): DirectPropertyLink | null {
  return (
    getDirectPropertyLinks(itemKeyframes).find(
      (link) => link.enabled && POSITION_LINK_TARGETS.has(link.targetProperty),
    ) ?? null
  )
}
