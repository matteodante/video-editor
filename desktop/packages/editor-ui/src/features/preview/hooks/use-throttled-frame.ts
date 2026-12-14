import { useState, useEffect } from 'react'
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

export function subscribeThrottledFrame(
  onFrame: (frame: number) => void,
  options: UseThrottledFrameOptions = {},
): () => void {
  const { updateDuringPlayback = false, updateDuringScrub = true, throttleMs = 100 } = options

  let lastEmittedFrame: number | undefined
  const emitFrame = (nextFrame: number) => {
    if (lastEmittedFrame === nextFrame) return
    lastEmittedFrame = nextFrame
    onFrame(nextFrame)
  }

  const initial = usePlaybackStore.getState()
  if (!initial.isPlaying) {
    emitFrame(resolvePausedFrame(initial, updateDuringScrub))
  }

  let wasPlaying = initial.isPlaying
  let lastUpdateTime = 0
  let trailingTimer: ReturnType<typeof setTimeout> | null = null
  const clearTrailing = () => {
    if (trailingTimer !== null) {
      clearTimeout(trailingTimer)
      trailingTimer = null
    }
  }

  const unsubscribe = usePlaybackStore.subscribe((state, previousState) => {
    const isPlaying = state.isPlaying
    const currentFrame = state.currentFrame

    if (wasPlaying && !isPlaying) {
      clearTrailing()
      emitFrame(resolvePausedFrame(state, updateDuringScrub))
      wasPlaying = isPlaying
      return
    }

    wasPlaying = isPlaying

    if (!isPlaying) {
      const previewWins =
        state.previewFrame !== null && state.previewFrameEpoch >= state.currentFrameEpoch
      if (previewWins) {
        if (!updateDuringScrub) {
          clearTrailing()
          return
        }
        const now = performance.now()
        const remaining = throttleMs - (now - lastUpdateTime)
        if (remaining <= 0) {
          clearTrailing()
          emitFrame(state.previewFrame!)
          lastUpdateTime = now
        } else if (trailingTimer === null) {
          trailingTimer = setTimeout(() => {
            trailingTimer = null
            const latest = usePlaybackStore.getState()
            if (!latest.isPlaying) {
              emitFrame(resolvePausedFrame(latest, true))
              lastUpdateTime = performance.now()
            }
          }, remaining)
        }
        return
      }
      clearTrailing()
      emitFrame(currentFrame)
      if (previousState.previewFrame !== null && state.previewFrame === null) {
        lastUpdateTime = performance.now()
      }
      return
    }

    if (!updateDuringPlayback) {
      return
    }

    const now = performance.now()
    if (now - lastUpdateTime >= throttleMs) {
      emitFrame(currentFrame)
      lastUpdateTime = now
    }
  })

  return () => {
    clearTrailing()
    unsubscribe()
  }
}

export function useThrottledFrame(options: UseThrottledFrameOptions = {}) {
  const { updateDuringPlayback = false, updateDuringScrub = true, throttleMs = 100 } = options

  const [frame, setFrame] = useState(() =>
    resolvePausedFrame(usePlaybackStore.getState(), updateDuringScrub),
  )

  useEffect(
    () =>
      subscribeThrottledFrame(setFrame, {
        updateDuringPlayback,
        updateDuringScrub,
        throttleMs,
      }),
    [updateDuringPlayback, updateDuringScrub, throttleMs],
  )

  return frame
}
