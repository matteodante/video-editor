import type {
  AnimatableProperty,
  TransformAnimatableProperty,
  ItemKeyframes,
  EasingType,
  Vector2,
  VectorAnimatableProperty,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { isAutoKeyframeEnabled } from '../stores/auto-keyframe-store'
import { useTransitionsStore } from '../deps/timeline-contract'
import { isFrameInTransitionRegion } from './transition-region'

interface AutoKeyframeAddOperation {
  type: 'add'
  itemId: string
  property: AnimatableProperty
  frame: number
  value: number
  easing?: EasingType
}

interface AutoKeyframeUpdateOperation {
  type: 'update'
  itemId: string
  property: AnimatableProperty
  keyframeId: string
  updates: { value?: number }
}

interface VectorAutoKeyframeAddOperation {
  type: 'vector-add'
  itemId: string
  property: VectorAnimatableProperty
  frame: number
  value: Vector2
  easing?: EasingType
}

interface VectorAutoKeyframeUpdateOperation {
  type: 'vector-update'
  itemId: string
  property: VectorAnimatableProperty
  keyframeId: string
  updates: { value: Vector2 }
}

export type AutoKeyframeOperation =
  | AutoKeyframeAddOperation
  | AutoKeyframeUpdateOperation
  | VectorAutoKeyframeAddOperation
  | VectorAutoKeyframeUpdateOperation

interface AutoKeyframeResult {
  handled: boolean
  action?: 'add' | 'update'
  existingKeyframeId?: string
}

/** A clip, or anything else with a span of its own, such as a 3D camera. */
type KeyframeTarget = Pick<TimelineItem, 'id' | 'from' | 'durationInFrames'>

function shouldAutoKeyframe(
  item: KeyframeTarget,
  itemKeyframes: ItemKeyframes | undefined,
  property: AnimatableProperty,
  relativeFrame: number,
): AutoKeyframeResult {
  if (relativeFrame < 0 || relativeFrame >= item.durationInFrames) {
    return { handled: false }
  }

  const propKeyframes = itemKeyframes?.properties.find((p) => p.property === property)

  const existingKeyframe = propKeyframes?.keyframes.find((k) => k.frame === relativeFrame)
  if (existingKeyframe) {
    return { handled: true, action: 'update', existingKeyframeId: existingKeyframe.id }
  }

  if (
    isFrameInTransitionRegion(
      relativeFrame,
      item.id,
      item,
      useTransitionsStore.getState().transitions,
    )
  ) {
    return { handled: false }
  }

  if (propKeyframes && propKeyframes.keyframes.length > 0) {
    return { handled: true, action: 'add' }
  }

  return isAutoKeyframeEnabled(item.id, property)
    ? { handled: true, action: 'add' }
    : { handled: false }
}

const VECTOR_AUTO_KEY_ALIASES: Record<
  VectorAnimatableProperty,
  readonly TransformAnimatableProperty[]
> = {
  position: ['x', 'y'],
  scale: ['width', 'height'],
  anchor: ['anchorX', 'anchorY'],
}

export function getVectorAutoKeyframeOperation(
  item: TimelineItem,
  itemKeyframes: ItemKeyframes | undefined,
  property: VectorAnimatableProperty,
  value: Vector2,
  currentFrame: number,
): AutoKeyframeOperation | null {
  const relativeFrame = currentFrame - item.from
  if (relativeFrame < 0 || relativeFrame >= item.durationInFrames) return null

  const lane = itemKeyframes?.vectorProperties?.find((candidate) => candidate.property === property)
  const existing = lane?.keyframes.find((keyframe) => keyframe.frame === relativeFrame)
  if (existing) {
    return {
      type: 'vector-update',
      itemId: item.id,
      property,
      keyframeId: existing.id,
      updates: { value },
    }
  }

  if (
    isFrameInTransitionRegion(
      relativeFrame,
      item.id,
      item,
      useTransitionsStore.getState().transitions,
    )
  ) {
    return null
  }

  const shouldAdd =
    Boolean(lane?.keyframes.length) ||
    VECTOR_AUTO_KEY_ALIASES[property].some((alias) => isAutoKeyframeEnabled(item.id, alias))
  if (!shouldAdd) return null

  return {
    type: 'vector-add',
    itemId: item.id,
    property,
    frame: relativeFrame,
    value,
    easing: 'linear',
  }
}

export function getAutoKeyframeOperation(
  item: KeyframeTarget,
  itemKeyframes: ItemKeyframes | undefined,
  property: AnimatableProperty,
  value: number,
  currentFrame: number,
): AutoKeyframeOperation | null {
  const relativeFrame = currentFrame - item.from
  const result = shouldAutoKeyframe(item, itemKeyframes, property, relativeFrame)

  if (!result.handled) {
    return null
  }

  if (result.action === 'update' && result.existingKeyframeId) {
    return {
      type: 'update',
      itemId: item.id,
      property,
      keyframeId: result.existingKeyframeId,
      updates: { value },
    }
  }

  return {
    type: 'add',
    itemId: item.id,
    property,
    frame: relativeFrame,
    value,
    easing: 'linear',
  }
}

