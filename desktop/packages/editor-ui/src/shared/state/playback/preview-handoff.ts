import { usePlaybackStore } from './store'

export function commitPreviewFrameToCurrentFrame(): void {
  const playback = usePlaybackStore.getState()
  if (playback.previewFrame === null) {
    return
  }

  playback.setScrubFrame(playback.previewFrame, playback.previewItemId)
  playback.setPreviewFrame(null)
}
