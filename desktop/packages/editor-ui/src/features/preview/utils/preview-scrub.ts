import { getResolvedPlaybackFrame, type usePlaybackStore } from '@/shared/state/playback'

export function resolveVideoPreviewSeekFrame(
  playback: Pick<
    ReturnType<typeof usePlaybackStore.getState>,
    'currentFrame' | 'currentFrameEpoch' | 'previewFrame' | 'previewFrameEpoch' | 'isPlaying'
  >,
): number {
  return getResolvedPlaybackFrame({
    ...playback,
    displayedFrame: null,
  })
}

type PreviewState = Parameters<typeof resolveVideoPreviewSeekFrame>[0]

// During a drag, let one seek reach the viewport and keep only the latest
// pointer position. Replacing every request before decode completes can
// freeze the picture for the entire backward pass on long-GOP footage.
export function createPreviewScrub(
  dispatch: (frame: number) => number | null,
  normalizePresented: (frame: number) => number = (frame) => frame,
) {
  let inFlight: number | null = null
  let pending: number | null = null
  let timer: ReturnType<typeof setTimeout> | null = null

  const clear = () => {
    if (timer !== null) clearTimeout(timer)
    timer = null
    inFlight = pending = null
  }

  const send = (frame: number) => {
    inFlight = dispatch(frame)
    // An engine restart or a dropped frame must not block subsequent moves.
    if (inFlight !== null) timer = setTimeout(advance, 1000)
  }

  function advance() {
    const next = pending
    clear()
    if (next !== null) send(next)
  }

  return {
    update(state: PreviewState) {
      const frame = resolveVideoPreviewSeekFrame(state)
      // setScrubFrame writes both fields in the same store update. Mouseup
      // clears previewFrame and must bypass the queue, even at the same x.
      if (state.previewFrame === null || state.currentFrame !== state.previewFrame ||
          state.currentFrameEpoch !== state.previewFrameEpoch || state.isPlaying) {
        clear()
        dispatch(frame)
      } else if (inFlight === null) {
        send(frame)
      } else {
        pending = frame
      }
    },
    presented(frame: number) {
      if (inFlight !== null && normalizePresented(frame) === inFlight) advance()
    },
    clear,
  }
}
