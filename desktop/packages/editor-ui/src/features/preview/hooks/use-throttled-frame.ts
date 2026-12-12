import { useState, useEffect, useRef } from 'react'
import { usePlaybackStore } from '@/shared/state/playback'

interface UseThrottledFrameOptions {
  updateDuringPlayback?: boolean
  updateDuringScrub?: boolean
  throttleMs?: number
}

export function resolvePausedFrame(
  state: Pick<
    ReturnType<typeof usePlaybackStore.getState>,
    'currentFrame' | 'previewFrame' | 'currentFrameEpoch' | 'previewFrameEpoch'
  >,
  updateDuringScrub: boolean,
): number {
  if (
    updateDuringScrub &&
    state.previewFrame !== null &&
    state.previewFrameEpoch >= state.currentFrameEpoch
  ) {
    return state.previewFrame
  }
  return state.currentFrame
}

export function useThrottledFrame(options: UseThrottledFrameOptions = {}) {
  const { updateDuringPlayback = false, updateDuringScrub = true, throttleMs = 100 } = options

  const [frame, setFrame] = useState(() =>
    resolvePausedFrame(usePlaybackStore.getState(), updateDuringScrub),
  )

  const lastUpdateTimeRef = useRef(0)
  useEffect(() => {
    let wasPlaying = usePlaybackStore.getState().isPlaying

    const unsubscribe = usePlaybackStore.subscribe((state, previousState) => {
      const isPlaying = state.isPlaying
      const currentFrame = state.currentFrame

      if (wasPlaying && !isPlaying) {
        setFrame(resolvePausedFrame(state, updateDuringScrub))
        wasPlaying = isPlaying
        return
      }

      wasPlaying = isPlaying

      if (!isPlaying) {
        if (state.previewFrame !== null) {
          if (!updateDuringScrub) {
            return
          }
          const now = performance.now()
          if (now - lastUpdateTimeRef.current >= throttleMs) {
            setFrame(resolvePausedFrame(state, true))
            lastUpdateTimeRef.current = now
          }
          return
        }
        setFrame(currentFrame)
        if (previousState.previewFrame !== null) {
          lastUpdateTimeRef.current = performance.now()
        }
        return
      }

      if (!updateDuringPlayback) {
        return
      }

      const now = performance.now()
      const timeSinceLastUpdate = now - lastUpdateTimeRef.current

      if (timeSinceLastUpdate >= throttleMs) {
        setFrame(currentFrame)
        lastUpdateTimeRef.current = now
      }
    })

    return () => {
      unsubscribe()
    }
  }, [updateDuringPlayback, updateDuringScrub, throttleMs])

  return frame
}
