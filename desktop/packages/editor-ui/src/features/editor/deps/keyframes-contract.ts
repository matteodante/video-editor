export { KeyframeToggle } from '@/features/keyframes/components/keyframe-toggle'
export { EasingCurveEditor } from '@/features/keyframes/components/dopesheet-editor/easing-curve-editor'
export { resolveAnimatedTransform } from '@/features/keyframes/utils/animated-transform-resolver'
export { resolveAnimatedShapeItem } from '@/features/keyframes/utils/animated-shape-item'
export { resolveAnimatedTextItem } from '@/features/keyframes/utils/animated-text-item'
export {
  getCropPropertyValue,
  resolveAnimatedCrop,
} from '@/features/keyframes/utils/animated-crop-resolver'
export {
  getCachedSessionEvaluatedScalar,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
  useSessionEvaluatedItem,
  useSessionEvaluatedItems,
} from '@/features/keyframes/utils/session-evaluation'
export { countTrimmedKeyframes } from '@/features/keyframes/utils/trimmed-keyframes'
export {
  getAutoKeyframeOperation,
  type AutoKeyframeOperation,
} from '@/features/keyframes/utils/auto-keyframe'
export { getAnimatablePropertiesForItem, getKeyframeEditorProperties } from '@/features/keyframes/utils/animatable-properties'
export {
  VECTOR_PROPERTY_PAIRS,
  findStoredVectorKeyframe,
  getEditorVectorKeyframeId,
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
  toVectorScalePercent,
  type VectorPropertyPair,
} from '@/features/keyframes/utils/vector-proxy'
export { getAnimatablePropertyBaseValue } from '@/features/keyframes/utils/animatable-property-base-value'
export { hasPathVertexKeyframes } from '@/features/keyframes/utils/path-animatable-properties'
export { getKeyframePropertyLabel } from '@/features/keyframes/utils/property-i18n'
export {
  MOTION_PRESETS,
  MOTION_PRESET_CATEGORIES,
  getMotionPresetAnchorFrame,
  motionPresetScalesBox,
  type MotionPreset,
  type MotionPresetCategory,
  type MotionThumbnail,
} from '@/features/keyframes/utils/motion-presets'
export {
  DEFAULT_MOTION_GENERATOR_SETTINGS,
  applyMotionGeneratorSettings,
  type MotionGeneratorSettings,
} from '@/features/keyframes/utils/motion-generator'
export {
  MOTION_MODULATORS,
  type MotionModulator,
} from '@/features/keyframes/utils/motion-modulators'
export {
  createMotionModifier,
  getMotionModifierSettings,
  updateMotionModifierSettings,
} from '@/features/keyframes/utils/motion-modifier-eval'
export { createMotionAnimationLayer } from '@/features/keyframes/utils/motion-layer-eval'
export { buildBakeMotionPlan } from '@/features/keyframes/utils/bake-motion'
export { setPropertyRangeCanvas } from '@/features/keyframes/property-value-ranges'
export { ExpressionControlsInspector } from '@/features/keyframes/components/expression-controls/expression-controls-inspector'
export { isAutoKeyframeEnabled } from '@/features/keyframes/stores/auto-keyframe-store'
export {
  CAMERA_ANIMATABLE_PROPERTIES,
  CAMERA_AXES,
  LIGHT_ANIMATABLE_PROPERTIES,
  LIGHT_AXES,
  LIGHT_EVALUATED_PROPERTIES,
  PARTICLE_ANIMATABLE_PROPERTIES,
  PARTICLE_EVALUATED_PROPERTIES,
  focalToZoom,
} from '@/features/keyframes/utils/scene3d-animatable-properties'
export { resolveEffectStackForPreview } from '@/features/keyframes/utils/effect-animatable-properties'
