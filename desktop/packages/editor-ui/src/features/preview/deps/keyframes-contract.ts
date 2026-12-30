export { useAnimatedTransform } from '@/features/keyframes/hooks/use-animated-transform'
export { isAutoKeyframeEnabled } from '@/features/keyframes/stores/auto-keyframe-store'
export { resolveAnimatedCrop } from '@/features/keyframes/utils/animated-crop-resolver'
export { useSessionEvaluatedItem } from '@/features/keyframes/utils/session-evaluation'
export {
  getAutoKeyframeOperation,
  getVectorAutoKeyframeOperation,
  type AutoKeyframeOperation,
} from '@/features/keyframes/utils/auto-keyframe'
export {
  CAMERA_ANIMATABLE_PROPERTIES,
  LIGHT_ANIMATABLE_PROPERTIES,
} from '@/features/keyframes/utils/scene3d-animatable-properties'
export { insertKeyframe } from '@/features/keyframes/utils/insert-keyframe'
export { removeMotionAnimationLayers } from '@/features/keyframes/utils/motion-layer-eval'
export { removeMotionModifiers } from '@/features/keyframes/utils/motion-modifier-eval'
export { isFrameInTransitionRegion } from '@/features/keyframes/utils/transition-region'
export { resolveAnimatedTextItem } from '@/features/keyframes/utils/animated-text-item'
export { resolveAnimatedShapeItem } from '@/features/keyframes/utils/animated-shape-item'
export {
  clonePathVertices,
  getChangedPathVertexValues,
  hasPathVertexKeyframes,
} from '@/features/keyframes/utils/path-animatable-properties'
export { resolveEffectStackForPreview } from '@/features/keyframes/utils/effect-animatable-properties'
