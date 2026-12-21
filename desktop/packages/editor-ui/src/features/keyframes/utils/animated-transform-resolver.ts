import type { ResolvedTransform } from '@/types/transform'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import type {
  DirectLinkableProperty,
  ItemKeyframes,
  LinkableAnimatableProperty,
  TransformAnimatableProperty,
  Vector2,
  VectorAnimatableProperty,
} from '@/types/keyframe'
import {
  areDirectLinkPropertiesCompatible,
  getDirectPropertyLinks,
  isShapeAnimatableProperty,
  isTransformAnimatableProperty,
  isVectorAnimatableProperty,
} from '@/types/keyframe'
import { getSourceDimensions, resolveTransform } from '../deps/composition-runtime-contract'
import {
  getCachedSessionEvaluatedTransform,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
} from './session-evaluation'
import { getShapeAnimatableBaseValue } from './shape-animatable-properties'
import { getVectorPropertyKeyframes, interpolateVectorPropertyValue } from './vector-interpolation'
import { rescaleTransformAnchor } from '@/shared/utils/transform-anchor'
import { applyMotionAnimationLayers } from './motion-layer-eval'
import { applyMotionModifiers } from './motion-modifier-eval'

const ANIMATABLE_TRANSFORM_PROPERTIES: TransformAnimatableProperty[] = [
  'x',
  'y',
  'width',
  'height',
  'anchorX',
  'anchorY',
  'rotation',
  'opacity',
  'cornerRadius',
]

export interface LinkedPropertyEvaluationContext {
  globalFrame: number
  canvas: CanvasSettings
  getItem: (itemId: string) => TimelineItem | undefined
  getKeyframes: (itemId: string) => ItemKeyframes | undefined
  getPreviewTransform?: (itemId: string) => Partial<ResolvedTransform> | undefined
}

interface LinkedTransformEvaluationState {
  cache: Map<string, number>
  vectorCache: Map<string, Vector2>
  active: Set<string>
}

function getPreLinkValue(
  item: TimelineItem,
  property: LinkableAnimatableProperty,
  context: LinkedPropertyEvaluationContext,
): number | null {
  let base: number
  if (isTransformAnimatableProperty(property)) {
    const resolved = resolveAnimatedTransform(
      resolveTransform(item, context.canvas, getSourceDimensions(item)),
      context.getKeyframes(item.id),
      context.globalFrame - item.from,
    )
    return resolved[property]
  } else if (isShapeAnimatableProperty(property) && item.type === 'shape') {
    base = getShapeAnimatableBaseValue(item, property)
  } else {
    return null
  }
  const keyframes = getPropertyKeyframes(context.getKeyframes(item.id), property)
  const relativeFrame = context.globalFrame - item.from
  return resolveKeyframedScalarValue(keyframes, relativeFrame, base, {
    itemId: item.id,
    property,
    globalFrame: context.globalFrame,
  })
}

export function resolveLinkedPropertyValue(
  itemId: string,
  property: LinkableAnimatableProperty,
  preLinkValue: number,
  context: LinkedPropertyEvaluationContext,
  state: LinkedTransformEvaluationState = {
    cache: new Map(),
    vectorCache: new Map(),
    active: new Set(),
  },
): number {
  const dependencyKey = `${itemId}:${property}`
  const cacheKey = `${dependencyKey}@${context.globalFrame}`
  const cached = state.cache.get(cacheKey)
  if (cached !== undefined) return cached

  if (state.active.has(dependencyKey)) return preLinkValue

  const link = getDirectPropertyLinks(context.getKeyframes(itemId)).find(
    (candidate) => candidate.targetProperty === property && candidate.enabled,
  )
  if (!link) {
    state.cache.set(cacheKey, preLinkValue)
    return preLinkValue
  }

  const sourceItem = context.getItem(link.sourceItemId)
  if (!sourceItem) {
    state.cache.set(cacheKey, preLinkValue)
    return preLinkValue
  }

  state.active.add(dependencyKey)
  const sourceContext =
    link.timeOffsetFrames === 0
      ? context
      : {
          ...context,
          globalFrame: context.globalFrame - link.timeOffsetFrames,
          getPreviewTransform: undefined,
        }
  if (isVectorAnimatableProperty(link.sourceProperty)) {
    state.active.delete(dependencyKey)
    state.cache.set(cacheKey, preLinkValue)
    return preLinkValue
  }
  const sourcePreLinkValue = getPreLinkValue(
    sourceItem,
    link.sourceProperty,
    sourceContext,
  )
  if (sourcePreLinkValue === null) {
    state.active.delete(dependencyKey)
    state.cache.set(cacheKey, preLinkValue)
    return preLinkValue
  }
  const linkedValue = resolveLinkedPropertyValue(
    sourceItem.id,
    link.sourceProperty,
    sourcePreLinkValue,
    sourceContext,
    state,
  )
  const value = getPreviewedScalarLinkValue(
    sourceItem.id,
    link.sourceProperty,
    linkedValue,
    sourceContext,
  )
  state.active.delete(dependencyKey)
  state.cache.set(cacheKey, value)
  return value
}

function getPreLinkVectorValue(
  item: TimelineItem,
  property: VectorAnimatableProperty,
  context: LinkedPropertyEvaluationContext,
): Vector2 {
  const base = resolveTransform(item, context.canvas, getSourceDimensions(item))
  const resolved = resolveAnimatedTransform(
    base,
    context.getKeyframes(item.id),
    context.globalFrame - item.from,
  )
  if (property === 'position') return { x: resolved.x, y: resolved.y }
  if (property === 'anchor') return { x: resolved.anchorX, y: resolved.anchorY }
  return {
    x: base.width === 0 ? 100 : (resolved.width / base.width) * 100,
    y: base.height === 0 ? 100 : (resolved.height / base.height) * 100,
  }
}

function getPreviewedScalarLinkValue(
  itemId: string,
  property: LinkableAnimatableProperty,
  fallback: number,
  context: LinkedPropertyEvaluationContext,
): number {
  if (!isTransformAnimatableProperty(property)) return fallback
  const previewValue = context.getPreviewTransform?.(itemId)?.[property]
  return typeof previewValue === 'number' ? previewValue : fallback
}

function getPreviewedVectorLinkValue(
  item: TimelineItem,
  property: VectorAnimatableProperty,
  fallback: Vector2,
  context: LinkedPropertyEvaluationContext,
): Vector2 {
  const preview = context.getPreviewTransform?.(item.id)
  if (!preview) return fallback
  if (property === 'position') return getPreviewedPositionValue(preview, fallback)
  if (property === 'anchor') return getPreviewedAnchorValue(preview, fallback)
  return getPreviewedScaleValue(item, preview, fallback, context.canvas)
}

function getPreviewedPositionValue(
  preview: Partial<ResolvedTransform>,
  fallback: Vector2,
): Vector2 {
  return {
    x: preview.x ?? fallback.x,
    y: preview.y ?? fallback.y,
  }
}

function getPreviewedAnchorValue(
  preview: Partial<ResolvedTransform>,
  fallback: Vector2,
): Vector2 {
  return {
    x: preview.anchorX ?? fallback.x,
    y: preview.anchorY ?? fallback.y,
  }
}

function getPreviewedScaleValue(
  item: TimelineItem,
  preview: Partial<ResolvedTransform>,
  fallback: Vector2,
  canvas: CanvasSettings,
): Vector2 {
  const base = resolveTransform(item, canvas, getSourceDimensions(item))
  return {
    x: getPreviewedScaleAxisValue(preview.width, fallback.x, base.width),
    y: getPreviewedScaleAxisValue(preview.height, fallback.y, base.height),
  }
}

function getPreviewedScaleAxisValue(
  preview: number | undefined,
  fallback: number,
  base: number,
): number {
  if (preview === undefined || base === 0) return fallback
  return (preview / base) * 100
}

function resolveLinkedVectorValue(
  itemId: string,
  property: VectorAnimatableProperty,
  preLinkValue: Vector2,
  context: LinkedPropertyEvaluationContext,
  state: LinkedTransformEvaluationState,
): Vector2 {
  const dependencyKey = `${itemId}:${property}`
  const cacheKey = `${dependencyKey}@${context.globalFrame}`
  const cached = state.vectorCache.get(cacheKey)
  if (cached) return cached
  if (state.active.has(dependencyKey)) return preLinkValue

  const link = getDirectPropertyLinks(context.getKeyframes(itemId)).find(
    (candidate) => candidate.targetProperty === property && candidate.enabled,
  )
  if (!link || !isVectorAnimatableProperty(link.sourceProperty)) {
    state.vectorCache.set(cacheKey, preLinkValue)
    return preLinkValue
  }
  const sourceItem = context.getItem(link.sourceItemId)
  if (!sourceItem) {
    state.vectorCache.set(cacheKey, preLinkValue)
    return preLinkValue
  }

  state.active.add(dependencyKey)
  const sourceContext =
    link.timeOffsetFrames === 0
      ? context
      : {
          ...context,
          globalFrame: context.globalFrame - link.timeOffsetFrames,
          getPreviewTransform: undefined,
        }
  const sourcePreLinkValue = getPreLinkVectorValue(sourceItem, link.sourceProperty, sourceContext)
  const linkedValue = resolveLinkedVectorValue(
    sourceItem.id,
    link.sourceProperty,
    sourcePreLinkValue,
    sourceContext,
    state,
  )
  const value = getPreviewedVectorLinkValue(
    sourceItem,
    link.sourceProperty,
    linkedValue,
    sourceContext,
  )
  state.active.delete(dependencyKey)
  state.vectorCache.set(cacheKey, value)
  return value
}

interface VectorTransformAnimation {
  result: ResolvedTransform
  hasPosition: boolean
  hasScale: boolean
  hasAnchor: boolean
}

function resolveVectorTransformAnimation(
  baseResolved: ResolvedTransform,
  itemKeyframes: ItemKeyframes,
  frame: number,
  fps: number | undefined,
): VectorTransformAnimation {
  const result = { ...baseResolved }
  const positionKeyframes = getVectorPropertyKeyframes(itemKeyframes, 'position')
  const scaleKeyframes = getVectorPropertyKeyframes(itemKeyframes, 'scale')
  const anchorKeyframes = getVectorPropertyKeyframes(itemKeyframes, 'anchor')

  if (positionKeyframes.length > 0) {
    const position = interpolateVectorPropertyValue(
      'position',
      positionKeyframes,
      frame,
      { x: baseResolved.x, y: baseResolved.y },
      fps,
    )
    result.x = position.x
    result.y = position.y
  }

  if (scaleKeyframes.length > 0) {
    const scale = interpolateVectorPropertyValue(
      'scale',
      scaleKeyframes,
      frame,
      { x: 100, y: 100 },
      fps,
    )
    result.width = baseResolved.width * (scale.x / 100)
    result.height = baseResolved.height * (scale.y / 100)
  }

  if (anchorKeyframes.length > 0) {
    const anchor = interpolateVectorPropertyValue(
      'anchor',
      anchorKeyframes,
      frame,
      { x: baseResolved.anchorX, y: baseResolved.anchorY },
      fps,
    )
    result.anchorX = anchor.x
    result.anchorY = anchor.y
  }

  return {
    result,
    hasPosition: positionKeyframes.length > 0,
    hasScale: scaleKeyframes.length > 0,
    hasAnchor: anchorKeyframes.length > 0,
  }
}

function isControlledByVectorAnimation(
  property: TransformAnimatableProperty,
  vectorAnimation: Pick<VectorTransformAnimation, 'hasPosition' | 'hasScale' | 'hasAnchor'>,
): boolean {
  if (vectorAnimation.hasPosition && (property === 'x' || property === 'y')) return true
  if (vectorAnimation.hasScale && (property === 'width' || property === 'height')) return true
  return vectorAnimation.hasAnchor && (property === 'anchorX' || property === 'anchorY')
}

function getVectorTransformValue(
  property: VectorAnimatableProperty,
  baseResolved: ResolvedTransform,
  vectorAnimation: VectorTransformAnimation,
): Vector2 {
  if (property === 'position') {
    return { x: vectorAnimation.result.x, y: vectorAnimation.result.y }
  }
  if (property === 'anchor') {
    return { x: vectorAnimation.result.anchorX, y: vectorAnimation.result.anchorY }
  }
  return {
    x: baseResolved.width === 0 ? 100 : (vectorAnimation.result.width / baseResolved.width) * 100,
    y:
      baseResolved.height === 0
        ? 100
        : (vectorAnimation.result.height / baseResolved.height) * 100,
  }
}

function applyVectorTransformValue(
  property: VectorAnimatableProperty,
  value: Vector2,
  baseResolved: ResolvedTransform,
  vectorAnimation: VectorTransformAnimation,
): void {
  if (property === 'position') {
    vectorAnimation.result.x = value.x
    vectorAnimation.result.y = value.y
    vectorAnimation.hasPosition = true
    return
  }
  if (property === 'anchor') {
    vectorAnimation.result.anchorX = value.x
    vectorAnimation.result.anchorY = value.y
    vectorAnimation.hasAnchor = true
    return
  }
  vectorAnimation.result.width = baseResolved.width * (value.x / 100)
  vectorAnimation.result.height = baseResolved.height * (value.y / 100)
  vectorAnimation.hasScale = true
}

function applyVectorPropertyLinks(params: {
  baseResolved: ResolvedTransform
  itemKeyframes: ItemKeyframes
  vectorAnimation: VectorTransformAnimation
  context: LinkedPropertyEvaluationContext
  state: LinkedTransformEvaluationState
}): void {
  const { baseResolved, itemKeyframes, vectorAnimation, context, state } = params
  for (const property of ['position', 'scale', 'anchor'] as const) {
    const hasLink = getDirectPropertyLinks(itemKeyframes).some(
      (candidate) => candidate.targetProperty === property && candidate.enabled,
    )
    if (!hasLink) continue
    const preLinkValue = getVectorTransformValue(property, baseResolved, vectorAnimation)
    const value = resolveLinkedVectorValue(
      itemKeyframes.itemId,
      property,
      preLinkValue,
      context,
      state,
    )
    applyVectorTransformValue(property, value, baseResolved, vectorAnimation)
  }
}

function resolveScalarTransformProperty(params: {
  property: TransformAnimatableProperty
  baseResolved: ResolvedTransform
  vectorAnimation: VectorTransformAnimation
  itemKeyframes: ItemKeyframes
  frame: number
  linkContext: LinkedPropertyEvaluationContext | undefined
  linkState: LinkedTransformEvaluationState
}): number {
  const { property, baseResolved, vectorAnimation, itemKeyframes, frame, linkContext, linkState } =
    params
  const keyframes = getPropertyKeyframes(itemKeyframes, property)
  const controlledByVector = isControlledByVectorAnimation(property, vectorAnimation)
  const baseValue = controlledByVector ? vectorAnimation.result[property] : baseResolved[property]
  const keyframedValue = controlledByVector
    ? baseValue
    : resolveKeyframedScalarValue(keyframes, frame, baseValue, {
        itemId: itemKeyframes.itemId,
        property,
        globalFrame: linkContext?.globalFrame,
      })

  if (linkContext) {
    return resolveLinkedPropertyValue(
      itemKeyframes.itemId,
      property,
      keyframedValue,
      linkContext,
      linkState,
    )
  }
  return keyframes.length > 0 ? keyframedValue : vectorAnimation.result[property]
}

/**
 * The keyframed transform of a layer at `frame`, with property links applied when `linkContext` is
 * given. Expressions are not applied: the Rust session alone evaluates them, so gizmos and panels
 * work on the keyframed (pre-expression) value.
 */
export function resolveAnimatedTransform(
  baseResolved: ResolvedTransform,
  itemKeyframes: ItemKeyframes | undefined,
  frame: number,
  linkContext?: LinkedPropertyEvaluationContext,
): ResolvedTransform {
  if (!itemKeyframes) {
    return baseResolved
  }

  if (linkContext) {
    const cachedLocal = getCachedSessionEvaluatedTransform(
      itemKeyframes.itemId,
      linkContext.globalFrame,
      'local',
    )
    if (cachedLocal) {
      return cachedLocal
    }
  }

  const vectorAnimation = resolveVectorTransformAnimation(
    baseResolved,
    itemKeyframes,
    frame,
    linkContext?.canvas.fps,
  )

  const linkState: LinkedTransformEvaluationState = {
    cache: new Map(),
    vectorCache: new Map(),
    active: new Set(),
  }

  if (linkContext) {
    applyVectorPropertyLinks({
      baseResolved,
      itemKeyframes,
      vectorAnimation,
      context: linkContext,
      state: linkState,
    })
  }

  for (const property of ANIMATABLE_TRANSFORM_PROPERTIES) {
    vectorAnimation.result[property] = resolveScalarTransformProperty({
      property,
      baseResolved,
      vectorAnimation,
      itemKeyframes,
      frame,
      linkContext,
      linkState,
    })
  }

  return vectorAnimation.result
}

export function resolveLocalMotionTransform(
  item: TimelineItem,
  base: ResolvedTransform,
  keys: ItemKeyframes | undefined,
  frame: number,
  canvas: CanvasSettings,
  context?: LinkedPropertyEvaluationContext,
): ResolvedTransform {
  // graph::local has already evaluated keyframes, motion layers and modifiers.
  const cached = context && getCachedSessionEvaluatedTransform(item.id, context.globalFrame, 'local')
  if (cached) return { ...base, ...cached }

  const animated = keys && hasKeyframeAnimation(keys)
    ? rescaleTransformAnchor(base, resolveAnimatedTransform(base, keys, frame, context), keys)
    : base
  const layered = applyMotionAnimationLayers(animated, item.motionLayers, frame)
  return applyMotionModifiers(layered, item.motionModifiers, {
    frame,
    fps: canvas.fps,
    frameWidth: canvas.width,
    frameHeight: canvas.height,
  })
}

export function hasKeyframeAnimation(itemKeyframes: ItemKeyframes | undefined): boolean {
  if (!itemKeyframes) return false
  return (
    itemKeyframes.properties.some((p) => p.keyframes.length > 0) ||
    (itemKeyframes.vectorProperties?.some((property) => property.keyframes.length > 0) ?? false) ||
    getDirectPropertyLinks(itemKeyframes).some((link) => link.enabled) ||
    (itemKeyframes.expressions?.some(
      (expression) => expression.type === 'expression' && expression.enabled,
    ) ?? false)
  )
}

function getDirectPropertyLink(
  itemKeyframes: ItemKeyframes | undefined,
  property: DirectLinkableProperty,
) {
  return getDirectPropertyLinks(itemKeyframes).find((link) => link.targetProperty === property)
}

export function wouldCreateDirectPropertyLinkCycle(
  itemId: string,
  property: DirectLinkableProperty,
  sourceItemId: string,
  sourceProperty: DirectLinkableProperty,
  getKeyframes: (candidateItemId: string) => ItemKeyframes | undefined,
): boolean {
  const targetKey = `${itemId}:${property}`
  let currentItemId = sourceItemId
  let currentProperty = sourceProperty
  const visited = new Set<string>()

  while (true) {
    const key = `${currentItemId}:${currentProperty}`
    if (key === targetKey) return true
    if (visited.has(key)) return false
    visited.add(key)

    const next = getDirectPropertyLink(getKeyframes(currentItemId), currentProperty)
    if (
      !next?.enabled ||
      !areDirectLinkPropertiesCompatible(currentProperty, next.sourceProperty)
    ) {
      return false
    }
    currentItemId = next.sourceItemId
    currentProperty = next.sourceProperty
  }
}
