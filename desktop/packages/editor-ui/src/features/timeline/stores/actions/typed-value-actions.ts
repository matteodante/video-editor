import { usePlaybackStore } from '@/shared/state/playback'
import { getMappedSelectionEffectEntry } from '@/types/effects'
import {
  buildEffectAnimatableProperty,
  parseEffectAnimatableProperty,
  type AnimatableProperty,
  type ItemKeyframes,
  type TransformAnimatableProperty,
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

/** The same property on another selected clip: an effect has an id of its own on each. */
function propertyOn(
  item: TimelineItem,
  first: TimelineItem | undefined,
  property: AnimatableProperty,
): AnimatableProperty | null {
  const parsed = parseEffectAnimatableProperty(property)
  if (!parsed) return property
  const own = getMappedSelectionEffectEntry(first?.effects, item.effects, parsed.effectId)
  return own && buildEffectAnimatableProperty(parsed.gpuEffectType, own.id, parsed.paramKey)
}

/** `getTypedValueBlock` for the selected clips. `properties` are named as on the first of them. */
export function getSelectionValueBlock(
  items: readonly (TimelineItem | undefined)[],
  lanes: readonly Lanes[],
  properties: readonly AnimatableProperty[],
  frame: number,
): 'outside' | 'transition' | null {
  for (const [index, item] of items.entries()) {
    if (!item || !lanes[index]) continue
    for (const property of properties) {
      const own = propertyOn(item, items[0], property)
      const block = own && getTypedValueBlock(item, lanes[index], own, frame)
      if (block) return block
    }
  }
  return null
}

/**
 * Stores one typed value on clips, as one undo step: a key under the playhead where the clip
 * animates `property`, its own value through `storeRest` elsewhere. An animated clip that can take no
 * key here is left alone: its keys would hide the value. A clip that `takesKey` leaves out goes with
 * the rest even when it is animated.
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
    const isKeyed = takesKey(item, lanes)
    const key = isKeyed ? getAutoKeyframeOperation(item, lanes, property, value, frame) : null
    if (key) keys.push(key)
    else if (!isKeyed || !hasLane(lanes, property)) rest.push(id)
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
      if (key) keys.push(key)
      if (key || hasLane(lanes, property)) delete own[property]
    }
    if (Object.keys(own).length > 0) rest.set(id, own)
  }
  applyKeyedAndStored(keys, rest.size > 0 ? () => storeRest(rest) : null)
}
