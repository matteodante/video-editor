export {
  resolveTransform,
  getSourceDimensions,
} from '@/infrastructure/composition/transform-resolver'
export { resolveItemTransformAtFrame } from '@/infrastructure/composition/frame-scene'
export type { PreviewPathVerticesOverride } from '@/infrastructure/composition/preview-path-override'
export { expandTextTransformToFitContent } from '@/infrastructure/composition/text-layout'
export {
  computeCornerPinHomography,
  invertCornerPinHomography,
  hasCornerPin,
  resolveCornerPinTargetRect,
  resolveCornerPinForSize,
  withCornerPinReferenceSize,
} from '@/infrastructure/composition/corner-pin'
export { getBestDomVideoElementForItem } from '@/infrastructure/composition/dom-video-element-registry'
export { getVideoTargetTimeSeconds } from '@/infrastructure/composition/video-timing'
export { resolveTrackRenderState } from '@/infrastructure/composition/scene-assembly'
