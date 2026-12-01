/**
 * Adapter exports for composition-runtime dependencies.
 * Timeline modules should import composition-runtime utilities from here.
 */

export {
  resolveTransform,
  getSourceDimensions,
} from '@/_legacy/runtime/composition-runtime/utils/transform-resolver'
export {
  resolveItemTransformAtFrame,
  resolveItemTransformAtRelativeFrame,
} from '@/_legacy/runtime/composition-runtime/utils/frame-scene'
export { resolveCornerPinTargetRect } from '@/_legacy/runtime/composition-runtime/utils/corner-pin'
export { needsCustomAudioDecoder } from '@/_legacy/runtime/composition-runtime/utils/audio-codec-detection'
export {
  getOrDecodeAudio,
  getOrDecodeAudioSliceForPlayback,
  startPreviewAudioConform,
  startPreviewAudioStartupWarm,
} from '@/_legacy/runtime/composition-runtime/utils/audio-decode-cache'
export { resolvePreviewAudioConformUrl } from '@/_legacy/runtime/composition-runtime/utils/preview-audio-conform'
