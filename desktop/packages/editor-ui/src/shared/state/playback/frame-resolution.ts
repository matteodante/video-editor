import type { PreviewBridgeState } from '@/shared/state/preview-bridge'
import type { PlaybackState } from './types'

type FrameResolutionInput = Pick<
  PlaybackState,
  'currentFrame' | 'previewFrame' | 'isPlaying' | 'currentFrameEpoch' | 'previewFrameEpoch'
> &
  Pick<PreviewBridgeState, 'displayedFrame'>

export function getResolvedPlaybackFrame(input: FrameResolutionInput): number {
  if (input.isPlaying) return input.currentFrame
  if (input.displayedFrame !== null) return input.displayedFrame
  if (input.previewFrame === null) return input.currentFrame
  return input.previewFrameEpoch >= input.currentFrameEpoch
    ? input.previewFrame
    : input.currentFrame
}
