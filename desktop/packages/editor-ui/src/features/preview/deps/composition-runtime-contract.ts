/**
 * Adapter exports for composition-runtime dependencies.
 * Preview modules should import composition-runtime modules from here.
 */

export { MainComposition } from '@/_legacy/runtime/composition-runtime/compositions/main-composition'
export {
  resolveTransform,
  getSourceDimensions,
} from '@/_legacy/runtime/composition-runtime/utils/transform-resolver'
export { resolveItemTransformAtFrame } from '@/_legacy/runtime/composition-runtime/utils/frame-scene'
export type { PreviewPathVerticesOverride } from '@/_legacy/runtime/composition-runtime/utils/preview-path-override'
export { expandTextTransformToFitContent } from '@/_legacy/runtime/composition-runtime/utils/text-layout'
export {
  computeCornerPinHomography,
  invertCornerPinHomography,
  hasCornerPin,
  resolveCornerPinTargetRect,
  resolveCornerPinForSize,
  withCornerPinReferenceSize,
} from '@/_legacy/runtime/composition-runtime/utils/corner-pin'
export { getBestDomVideoElementForItem } from '@/_legacy/runtime/composition-runtime/utils/dom-video-element-registry'
export { getVideoTargetTimeSeconds } from '@/_legacy/runtime/composition-runtime/utils/video-timing'
export { resolveTrackRenderState } from '@/_legacy/runtime/composition-runtime/utils/scene-assembly'
