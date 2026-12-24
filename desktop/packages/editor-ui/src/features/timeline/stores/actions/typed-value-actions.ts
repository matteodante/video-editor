import { usePlaybackStore } from '@/shared/state/playback'
import type {
  AnimatableProperty,
  ItemKeyframes,
  TransformAnimatableProperty,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type { TransformProperties } from '@/types/transform'
import {
  VECTOR_PROPERTY_PAIRS,
  getVectorPropertyProxy,
  toVectorScalePercent,
  type AutoKeyframeOperation,
} from '../../deps/keyframes'
import { getAutoKeyframeOperation, getVectorAutoKeyframeOperation } from '../../deps/auto-keyframe'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { applyKeyedAndStored } from './keyed-and-stored'

type Lanes = ItemKeyframes | undefined

function hasVectorLane(lanes: Lanes, property: AnimatableProperty): boolean {
  const vector = getVectorPropertyProxy(property)?.property
  return lanes?.vectorProperties?.some((lane) => lane.property === vector && lane.keyframes.length > 0) ?? false
}

function hasLane(lanes: Lanes, property: AnimatableProperty): boolean {
  return lanes?.properties.some((lane) => lane.property === property && lane.keyframes.length > 0) ?? false
}

/**
 * Why a value typed for `property` would not be seen at `frame`: the clip animates it, and no key
 * can be set there. Null when the value can be changed.
 */
export function getTypedValueBlock(
  item: TimelineItem,
  lanes: Lanes,
  property: AnimatableProperty,
  frame: number,
): 'outside' | 'transition' | null {
  const vector = getVectorPropertyProxy(property)?.property
  const isVector = vector !== undefined && hasVectorLane(lanes, property)
  if (!isVector && !hasLane(lanes, property)) return null
  const key = isVector
    ? getVectorAutoKeyframeOperation(item, lanes, vector, { x: 0, y: 0 }, frame)
    : getAutoKeyframeOperation(item, lanes, property, 0, frame)
  if (key) return null
  const isInside = frame >= item.from && frame < item.from + item.durationInFrames
  return isInside ? 'transition' : 'outside'
}

/**
 * Stores one typed value on clips, as one undo step: a key under the playhead where the clip
 * animates `property`, its own value through `storeRest` elsewhere. A clip that `takesKey` leaves
 * out goes with the rest even when it is animated.
 */
export function storeTypedValue(
  itemIds: readonly string[],
  property: AnimatableProperty,
  value: number,
  storeRest: (itemIds: string[]) => void,
  takesKey: (item: TimelineItem, lanes: Lanes) => boolean = () => true,
): void {
  const { itemById } = useItemsStore.getState()
  const { keyframesByItemId } = useKeyframesStore.getState()
  const frame = usePlaybackStore.getState().currentFrame
  const keys: AutoKeyframeOperation[] = []
  const rest: string[] = []
  for (const id of itemIds) {
    const item = itemById[id]
    if (!item) continue
    const lanes = keyframesByItemId[id]
    const key = takesKey(item, lanes)
      ? getAutoKeyframeOperation(item, lanes, property, value, frame)
      : null
    if (key) keys.push(key)
    else rest.push(id)
  }
  applyKeyedAndStored(keys, rest.length > 0 ? () => storeRest(rest) : null)
}

export type TransformValues = Partial<Record<TransformAnimatableProperty, number>>

export interface TypedTransform {
  values: TransformValues
  /** What the clip shows now: a key of a pair holds both of its values. */
  shown: TransformValues
  /** The size without animation, which a scale is a percentage of. */
  base: { width: number; height: number }
}

/** `storeTypedValue` for the fields of the transform, where a key can hold two of them. */
export function storeTypedTransforms(
  typed: ReadonlyMap<string, TypedTransform>,
  storeRest: (rest: Map<string, Partial<TransformProperties>>) => void,
): void {
  const { itemById } = useItemsStore.getState()
  const { keyframesByItemId } = useKeyframesStore.getState()
  const frame = usePlaybackStore.getState().currentFrame
  const keys: AutoKeyframeOperation[] = []
  const rest = new Map<string, Partial<TransformProperties>>()
  for (const [id, { values, shown, base }] of typed) {
    const item = itemById[id]
    if (!item) continue
    const lanes = keyframesByItemId[id]
    const own: TransformValues = { ...values }
    for (const { property, primary, secondary } of VECTOR_PROPERTY_PAIRS) {
      if (own[primary] === undefined && own[secondary] === undefined) continue
      if (!hasVectorLane(lanes, primary)) continue
      const x = own[primary] ?? shown[primary] ?? 0
      const y = own[secondary] ?? shown[secondary] ?? 0
      const value =
        property === 'scale'
          ? { x: toVectorScalePercent(x, base.width), y: toVectorScalePercent(y, base.height) }
          : { x, y }
      const key = getVectorAutoKeyframeOperation(item, lanes, property, value, frame)
      if (key) keys.push(key)
      delete own[primary]
      delete own[secondary]
    }
    for (const property of Object.keys(own) as TransformAnimatableProperty[]) {
      const key = getAutoKeyframeOperation(item, lanes, property, own[property]!, frame)
      if (!key) continue
      keys.push(key)
      delete own[property]
    }
    if (Object.keys(own).length > 0) rest.set(id, own)
  }
  applyKeyedAndStored(keys, rest.size > 0 ? () => storeRest(rest) : null)
}
