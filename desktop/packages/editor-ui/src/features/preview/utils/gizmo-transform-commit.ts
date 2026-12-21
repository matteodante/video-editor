import type { AutoKeyframeOperation } from '@/features/preview/deps/keyframes'
import {
  getAutoKeyframeOperation,
  getVectorAutoKeyframeOperation,
  isAutoKeyframeEnabled,
  removeMotionAnimationLayers,
  removeMotionModifiers,
} from '@/features/preview/deps/keyframes'
import type { ItemKeyframes, TransformAnimatableProperty, VectorAnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type {
  CanvasSettings,
  ResolvedTransform,
  TransformProperties,
} from '@/types/transform'
import { worldToLocalTransform } from '@/shared/utils/transform-parenting'
import { resolveItemTransformAtFrame } from '@/features/preview/deps/composition-runtime'
import { hasAnimatedTransformAxis } from '@/shared/utils/transform-anchor'

export function resolveGizmoCommitParentWorld(params: {
  item: TimelineItem
  canvas: CanvasSettings
  frame: number
  getItem: (itemId: string) => TimelineItem | undefined
  getKeyframes: (itemId: string) => ItemKeyframes | undefined
}): ResolvedTransform | undefined {
  const parentId = params.item.transformParent?.parentItemId
  if (!parentId) return undefined
  const parent = params.getItem(parentId)
  if (!parent) return undefined

  return resolveItemTransformAtFrame(parent, {
    canvas: params.canvas,
    frame: params.frame,
    keyframes: params.getKeyframes(parent.id),
    getItem: params.getItem,
    getKeyframes: params.getKeyframes,
  })
}

export function resolveEditableGizmoTransform(params: {
  item: TimelineItem
  visualTransform: ResolvedTransform
  parentVisualTransform?: ResolvedTransform
  relativeFrame: number
  fps: number
  frameWidth: number
  frameHeight: number
}): ResolvedTransform {
  const localVisual = worldToLocalTransform(
    params.visualTransform,
    params.item.transformParent,
    params.parentVisualTransform,
  )
  const withoutModifiers = removeMotionModifiers(
    localVisual,
    params.item.motionModifiers,
    {
      frame: params.relativeFrame,
      fps: params.fps,
      frameWidth: params.frameWidth,
      frameHeight: params.frameHeight,
    },
  )
  return removeMotionAnimationLayers(
    withoutModifiers,
    params.item.motionLayers,
    params.relativeFrame,
  )
}

type Axis = 'x' | 'y'
type Dimension = 'width' | 'height'
type Anchor = 'anchorX' | 'anchorY'

const AXES = [
  ['x', 'width', 'anchorX'],
  ['y', 'height', 'anchorY'],
] as const

interface GizmoCommitParams {
  item: TimelineItem
  itemKeyframes: ItemKeyframes | undefined
  transform: ResolvedTransform
  startTransform: ResolvedTransform
  baseTransform: ResolvedTransform
  currentFrame: number
  editingAnchor?: boolean
}

function hasVectorLane(keys: ItemKeyframes | undefined, property: VectorAnimatableProperty) {
  return keys?.vectorProperties?.some((lane) => lane.property === property && lane.keyframes.length > 0)
}

function hasScalarLane(keys: ItemKeyframes | undefined, property: TransformAnimatableProperty) {
  return keys?.properties.some((lane) => lane.property === property && lane.keyframes.length > 0)
}

// Invert ResolvedTransform::rescale_anchor before writing position or a static pivot.
// During animated scaling, Rust pins an unanimated pivot by shifting the displayed
// centre. Saving that shifted centre as a position key would apply the offset twice.
function storedAxis(
  params: GizmoCommitParams,
  visual: ResolvedTransform,
  axis: Axis,
  dimension: Dimension,
  anchor: Anchor,
  final: boolean,
) {
  const { item, itemKeyframes: keys, baseTransform: base } = params
  const sizeKeyed = hasAnimatedTransformAxis(keys, dimension) ||
    (final && changed(visual[dimension], params.startTransform[dimension]) && isAutoKeyframeEnabled(item.id, dimension))
  const pivotChanged = final && params.editingAnchor && changed(visual[anchor], params.startTransform[anchor])
  const explicit = hasAnimatedTransformAxis(keys, anchor) ||
    (pivotChanged && isAutoKeyframeEnabled(item.id, anchor))
  if (!sizeKeyed || explicit || Math.abs(visual[dimension]) <= 1e-9 || Math.abs(base[dimension]) <= 1e-9) {
    return { position: visual[axis], anchor: visual[anchor] }
  }
  const baseAnchor = pivotChanged
    ? visual[anchor] * (base[dimension] / visual[dimension])
    : base[anchor]
  const baseOffset = baseAnchor - base[dimension] / 2
  const scaledOffset = baseOffset * (visual[dimension] / base[dimension])
  return { position: visual[axis] + scaledOffset - baseOffset, anchor: baseAnchor }
}

function changed(a: number, b: number) {
  return Math.abs(a - b) > 1e-6
}

export function buildGizmoTransformCommit(params: GizmoCommitParams) {
  const { item, itemKeyframes: keys, baseTransform: base, currentFrame } = params
  const before = { ...params.startTransform }
  const after = { ...params.transform }
  for (const [axis, dimension, anchor] of AXES) {
    const start = storedAxis(params, before, axis, dimension, anchor, false)
    const end = storedAxis(params, after, axis, dimension, anchor, true)
    before[axis] = start.position
    after[axis] = end.position
    before[anchor] = start.anchor
    after[anchor] = end.anchor
  }

  const autoOps: AutoKeyframeOperation[] = []
  const transformProps: Partial<TransformProperties> = {}
  function scalar(property: TransformAnimatableProperty) {
    if (!changed(before[property], after[property])) return
    const op = getAutoKeyframeOperation(item, keys, property, after[property], currentFrame)
    if (op) autoOps.push(op)
    else if (!hasScalarLane(keys, property)) transformProps[property] = after[property]
  }
  function pair(property: VectorAnimatableProperty, x: Axis | Dimension | Anchor, y: Axis | Dimension | Anchor) {
    if (!changed(before[x], after[x]) && !changed(before[y], after[y])) return
    if (!hasVectorLane(keys, property)) {
      scalar(x)
      scalar(y)
      return
    }
    const value = property === 'scale'
      ? { x: base.width ? after.width / base.width * 100 : 100, y: base.height ? after.height / base.height * 100 : 100 }
      : { x: after[x], y: after[y] }
    const op = getVectorAutoKeyframeOperation(item, keys, property, value, currentFrame)
    if (op) autoOps.push(op)
  }

  // Inserting even the same value between two keys changes the easing curve.
  pair('position', 'x', 'y')
  if (params.editingAnchor) {
    pair('anchor', 'anchorX', 'anchorY')
  } else {
    pair('scale', 'width', 'height')
    scalar('rotation')
  }
  return { autoOps, transformProps, shouldUpdateBase: Object.keys(transformProps).length > 0 }
}
