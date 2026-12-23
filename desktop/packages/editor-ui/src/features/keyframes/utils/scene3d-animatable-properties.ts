import type { AnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'

export const SCENE3D_ANIMATABLE_PROPERTIES = [
  'z',
  'scaleX',
  'scaleY',
  'scaleZ',
  'anchorZ',
  'rotationX',
  'rotationY',
  'rotationZ',
] as const satisfies readonly AnimatableProperty[]

interface StoredTransform3d {
  is3d?: boolean
  position?: readonly number[]
  scale?: readonly number[]
  anchor?: readonly number[]
  rotation?: readonly number[]
}

/** The engine's record travels with the item; the item's own type does not name it. */
function transform3dOf(item: TimelineItem): StoredTransform3d | undefined {
  return (item as { transform3d?: StoredTransform3d }).transform3d
}

export function getScene3dAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  const stored = transform3dOf(item)
  return stored && stored.is3d !== false ? [...SCENE3D_ANIMATABLE_PROPERTIES] : []
}

/** The value without keyframes, `undefined` for a property 3D layers do not have. */
export function getScene3dPropertyBaseValue(
  item: TimelineItem,
  property: AnimatableProperty,
): number | undefined {
  const stored = transform3dOf(item)
  switch (property) {
    case 'z':
      return stored?.position?.[2] ?? 0
    case 'scaleX':
      return stored?.scale?.[0] ?? 100
    case 'scaleY':
      return stored?.scale?.[1] ?? 100
    case 'scaleZ':
      return stored?.scale?.[2] ?? 100
    case 'anchorZ':
      return stored?.anchor?.[2] ?? 0
    case 'rotationX':
      return stored?.rotation?.[0] ?? 0
    case 'rotationY':
      return stored?.rotation?.[1] ?? 0
    case 'rotationZ':
      return stored?.rotation?.[2] ?? 0
    default:
      return undefined
  }
}
