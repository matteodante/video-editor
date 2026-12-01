/**
 * Adapter exports for player-layer dependencies.
 * Composition runtime modules should import player hooks/components from here.
 */

export {
  AbsoluteFill,
  Sequence,
  SequenceContext,
  interpolate,
  useSequenceContext,
} from '@/_legacy/runtime/player/composition'
export { VideoConfigProvider } from '@/_legacy/runtime/player/VideoConfigProvider'
export { useVideoConfig } from '@/_legacy/runtime/player/video-config-context'
export { useBridgedIsPlaying } from '@/_legacy/runtime/player/clock'
export {
  useClock,
  useClockFrameSelector,
  useClockPlaybackRate,
} from '@/_legacy/runtime/player/clock/clock-hooks'
export { useVideoSourcePool } from '@/_legacy/runtime/player/video/VideoSourcePoolContext'
export { isVideoPoolAbortError } from '@/_legacy/runtime/player/video/VideoSourcePool'
