export {
  resolveTransform,
  getSourceDimensions,
} from '@/infrastructure/composition/transform-resolver'
export {
  resolveItemTransformAtFrame,
  resolveItemTransformAtRelativeFrame,
} from '@/infrastructure/composition/frame-scene'
export { resolveCornerPinTargetRect } from '@/infrastructure/composition/corner-pin'
export { needsCustomAudioDecoder } from '@/infrastructure/audio/audio-codec-detection'
export {
  getOrDecodeAudio,
  getOrDecodeAudioSliceForPlayback,
  startPreviewAudioConform,
  startPreviewAudioStartupWarm,
} from '@/infrastructure/audio/audio-decode-cache'
export { resolvePreviewAudioConformUrl } from '@/infrastructure/audio/preview-audio-conform'
