import type { ItemKeyframes } from '@/types/keyframe'
import type { ShapeItem } from '@/types/timeline'
import { getPropertyKeyframes, resolveKeyframedScalarValue } from './session-evaluation'
import type { LinkedPropertyEvaluationContext } from './animated-transform-resolver'
import { resolveLinkedPropertyValue } from './animated-transform-resolver'
import {
  getShapeAnimatableBaseValue,
  SHAPE_ANIMATABLE_PROPERTIES,
} from './shape-animatable-properties'
import {
  clonePathVertices,
  getPathVertexAnimatableProperties,
  getPathVertexPropertyValue,
  setPathVertexPropertyValue,
} from './path-animatable-properties'

export {
  getShapeAnimatableBaseValue,
} from './shape-animatable-properties'

function resolveAnimatedPathVertices(
  item: ShapeItem,
  itemKeyframes: ItemKeyframes,
  frame: number,
) {
  if (item.shapeType !== 'path' || !item.pathVertices) return undefined

  const pathVertices = clonePathVertices(item.pathVertices)
  let hasAnimatedPath = false
  for (const property of getPathVertexAnimatableProperties(item.pathVertices)) {
    const keyframes = getPropertyKeyframes(itemKeyframes, property)
    if (keyframes.length === 0) continue
    const value = resolveKeyframedScalarValue(
      keyframes,
      frame,
      getPathVertexPropertyValue(item.pathVertices, property),
      { itemId: item.id, property, globalFrame: item.from + frame },
    )
    setPathVertexPropertyValue(pathVertices, property, value)
    hasAnimatedPath = true
  }
  return hasAnimatedPath ? pathVertices : undefined
}

export function resolveAnimatedShapeItem(
  item: ShapeItem,
  itemKeyframes: ItemKeyframes | undefined,
  frame: number,
  linkContext?: LinkedPropertyEvaluationContext,
): ShapeItem {
  if (!itemKeyframes) return item

  const resolved = { ...item }
  for (const property of SHAPE_ANIMATABLE_PROPERTIES) {
    const keyframes = getPropertyKeyframes(itemKeyframes, property)
    const baseValue = getShapeAnimatableBaseValue(item, property)
    const keyframedValue = resolveKeyframedScalarValue(keyframes, frame, baseValue, {
      itemId: item.id,
      property,
      globalFrame: item.from + frame,
    })
    if (linkContext) {
      resolved[property] = resolveLinkedPropertyValue(item.id, property, keyframedValue, linkContext)
    } else if (keyframes.length > 0) {
      resolved[property] = keyframedValue
    }
  }

  const animatedPathVertices = resolveAnimatedPathVertices(item, itemKeyframes, frame)
  if (animatedPathVertices) resolved.pathVertices = animatedPathVertices

  return resolved
}
