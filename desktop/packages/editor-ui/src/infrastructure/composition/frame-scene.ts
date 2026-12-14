import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
import { resolveTransform, getSourceDimensions } from './transform-resolver'
import { expandTextTransformToFitContent } from './text-layout'
import {
  resolveAnimatedTransform,
  hasKeyframeAnimation,
  type LinkedPropertyEvaluationContext,
} from '@/features/keyframes/utils/animated-transform-resolver'
import { resolveAnimatedTextItem } from '@/features/keyframes/utils/animated-text-item'
import { applyMotionAnimationLayers } from '@/features/keyframes/utils/motion-layer-eval'
import { applyMotionModifiers } from '@/features/keyframes/utils/motion-modifier-eval'
import { hasCornerPin } from './corner-pin'
import { resolveTransformHierarchy } from '@/shared/utils/transform-parenting'

export type TransformOverride = Partial<ResolvedTransform> | undefined

function applyTransformOverride(
  baseTransform: ResolvedTransform,
  override?: TransformOverride,
): ResolvedTransform {
  if (!override) return baseTransform

  const hasAnchorX = Object.prototype.hasOwnProperty.call(override, 'anchorX')
  const hasAnchorY = Object.prototype.hasOwnProperty.call(override, 'anchorY')

  return {
    ...baseTransform,
    ...override,
    anchorX:
      hasAnchorX && override.anchorX === undefined
        ? (override.width ?? baseTransform.width) / 2
        : (override.anchorX ?? baseTransform.anchorX),
    anchorY:
      hasAnchorY && override.anchorY === undefined
        ? (override.height ?? baseTransform.height) / 2
        : (override.anchorY ?? baseTransform.anchorY),
    opacity: override.opacity ?? baseTransform.opacity,
    cornerRadius: override.cornerRadius ?? baseTransform.cornerRadius,
  }
}

export function resolveItemTransformAtRelativeFrame(
  item: TimelineItem,
  {
    canvas,
    relativeFrame,
    keyframes,
    previewTransform,
    expressionContext,
  }: {
    canvas: CanvasSettings
    relativeFrame: number
    keyframes?: ItemKeyframes
    previewTransform?: TransformOverride
    expressionContext?: LinkedPropertyEvaluationContext
  },
): ResolvedTransform {
  const baseResolved = resolveTransform(item, canvas, getSourceDimensions(item))
  const animatedResolved =
    keyframes && hasKeyframeAnimation(keyframes)
      ? resolveAnimatedTransform(baseResolved, keyframes, relativeFrame, expressionContext)
      : baseResolved

  const layeredResolved = applyMotionAnimationLayers(
    animatedResolved,
    item.motionLayers,
    relativeFrame,
  )
  const modulatedResolved = applyMotionModifiers(layeredResolved, item.motionModifiers, {
    frame: relativeFrame,
    fps: canvas.fps,
    frameWidth: canvas.width,
    frameHeight: canvas.height,
  })

  const resolved = applyTransformOverride(modulatedResolved, previewTransform)

  return item.type === 'text' && !hasCornerPin(item.cornerPin)
    ? expandTextTransformToFitContent(
        resolveAnimatedTextItem(item, keyframes, relativeFrame, canvas),
        resolved,
      )
    : resolved
}

export function resolveItemTransformAtFrame(
  item: TimelineItem,
  {
    canvas,
    frame,
    keyframes,
    previewTransform,
    getItem,
    getKeyframes,
    getPreviewTransform,
  }: {
    canvas: CanvasSettings
    frame: number
    keyframes?: ItemKeyframes
    previewTransform?: TransformOverride
    getItem?: (itemId: string) => TimelineItem | undefined
    getKeyframes?: (itemId: string) => ItemKeyframes | undefined
    getPreviewTransform?: (itemId: string) => TransformOverride
  },
): ResolvedTransform {
  const resolveLocal = (candidate: TimelineItem) =>
    resolveItemTransformAtRelativeFrame(candidate, {
      canvas,
      relativeFrame: frame - candidate.from,
      keyframes: candidate.id === item.id ? keyframes : getKeyframes?.(candidate.id),
      previewTransform:
        candidate.id === item.id
          ? (previewTransform ?? getPreviewTransform?.(candidate.id))
          : getPreviewTransform?.(candidate.id),
      expressionContext:
        getItem && getKeyframes
          ? { globalFrame: frame, canvas, getItem, getKeyframes, getPreviewTransform }
          : undefined,
    })

  if (!getItem) return resolveLocal(item)
  return resolveTransformHierarchy(item, { getItem, resolveLocal })
}

