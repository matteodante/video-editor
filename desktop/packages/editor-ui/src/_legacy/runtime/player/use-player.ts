import { useCallback, useEffect, useRef, useMemo, useState } from 'react'
import { PlayerEmitter, usePlayerEmitter } from './event-emitter'
import {
  useBridgedTimelinePlayback,
  useBridgedSetTimelineContext,
  useBridgedSetTimelineFrame,
  useBridgedActualLastFrame,
  useBridgedActualFirstFrame,
  useClock,
} from './clock'

interface UsePlayerMethods {
  frameBack: (frames: number) => void
  frameForward: (frames: number) => void
  isLastFrame: boolean
  isFirstFrame: boolean
  emitter: PlayerEmitter
  playing: boolean
  play: () => void
  pause: () => void
  pauseAndReturnToPlayStart: () => void
  seek: (newFrame: number) => void
  getCurrentFrame: () => number
  isPlaying: () => boolean
  hasPlayed: boolean
  isBuffering: () => boolean
  toggle: () => void
  setPlaybackRate: (rate: number) => void
  getPlaybackRate: () => number
}

export function usePlayer(
  durationInFrames: number,
  options: {
    loop?: boolean
    onEnded?: () => void
  } = {},
): UsePlayerMethods {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars
  const { loop: _loop = false, onEnded: _onEnded } = options

  const {
    playing: isPlayingState,
    imperativePlaying,
    playbackRate,
    setPlaybackRate: setClockPlaybackRate,
  } = useBridgedTimelinePlayback()
  const { setPlaying } = useBridgedSetTimelineContext()
  const setTimelineFrame = useBridgedSetTimelineFrame()
  const emitter = usePlayerEmitter()
  const clock = useClock()

  const [hasPlayed, setHasPlayed] = useState(false)

  const playStart = useRef(0)
  const frameRef = useRef(clock.currentFrame)
  const bufferingRef = useRef(false)

  useEffect(() => {
    frameRef.current = clock.currentFrame
    return clock.onFrameChange((frame) => {
      frameRef.current = frame
    })
  }, [clock])

  const lastFrame = useBridgedActualLastFrame(durationInFrames)
  const firstFrame = useBridgedActualFirstFrame()

  const seek = useCallback(
    (newFrame: number) => {
      let clampedFrame = Math.max(firstFrame, Math.min(newFrame, lastFrame))

      if (clampedFrame < firstFrame) clampedFrame = firstFrame
      if (clampedFrame > lastFrame) clampedFrame = lastFrame

      frameRef.current = clampedFrame
      setTimelineFrame(clampedFrame)
      emitter.dispatchSeek(clampedFrame)
    },
    [firstFrame, lastFrame, setTimelineFrame, emitter],
  )

  const play = useCallback(() => {
    if (imperativePlaying.current) {
      return
    }

    setHasPlayed(true)

    if (frameRef.current >= lastFrame) {
      seek(firstFrame)
    }

    imperativePlaying.current = true
    setPlaying(true)
    emitter.dispatchPlay()
  }, [imperativePlaying, lastFrame, firstFrame, setPlaying, emitter, seek])

  const pause = useCallback(() => {
    if (imperativePlaying.current) {
      imperativePlaying.current = false
      setPlaying(false)
      emitter.dispatchPause()
    }
  }, [imperativePlaying, setPlaying, emitter])

  const pauseAndReturnToPlayStart = useCallback(() => {
    if (imperativePlaying.current) {
      imperativePlaying.current = false
      frameRef.current = playStart.current
      setTimelineFrame(playStart.current)
      setPlaying(false)
      emitter.dispatchPause()
    }
  }, [imperativePlaying, setTimelineFrame, setPlaying, emitter])

  const toggle = useCallback(() => {
    if (imperativePlaying.current) {
      pause()
    } else {
      play()
    }
  }, [imperativePlaying, pause, play])

  const isPlaying = useCallback(() => {
    return imperativePlaying.current
  }, [imperativePlaying])

  const getCurrentFrame = useCallback(() => {
    return frameRef.current
  }, [])

  const getPlaybackRate = useCallback(() => {
    return playbackRate
  }, [playbackRate])

  const setPlaybackRate = useCallback(
    (rate: number) => {
      setClockPlaybackRate(rate)
      emitter.dispatchRateChange(rate)
    },
    [emitter, setClockPlaybackRate],
  )

  const isBuffering = useCallback(() => {
    return bufferingRef.current
  }, [])

  const frameBack = useCallback(
    (frames: number) => {
      if (imperativePlaying.current) {
        return
      }

      const prevFrame = frameRef.current
      const newFrame = Math.max(firstFrame, prevFrame - frames)

      if (prevFrame !== newFrame) {
        seek(newFrame)
      }
    },
    [imperativePlaying, firstFrame, seek],
  )

  const frameForward = useCallback(
    (frames: number) => {
      if (imperativePlaying.current) {
        return
      }

      const prevFrame = frameRef.current
      const newFrame = Math.min(lastFrame, prevFrame + frames)

      if (prevFrame !== newFrame) {
        seek(newFrame)
      }
    },
    [imperativePlaying, lastFrame, seek],
  )

  const returnValue: UsePlayerMethods = useMemo(() => {
    return {
      frameBack,
      frameForward,
      isLastFrame: frameRef.current === lastFrame,
      isFirstFrame: frameRef.current === firstFrame,
      emitter,
      playing: isPlayingState,
      play,
      pause,
      pauseAndReturnToPlayStart,
      seek,
      getCurrentFrame,
      isPlaying,
      hasPlayed,
      isBuffering,
      toggle,
      setPlaybackRate,
      getPlaybackRate,
    }
  }, [
    frameBack,
    frameForward,
    lastFrame,
    firstFrame,
    emitter,
    isPlayingState,
    play,
    pause,
    pauseAndReturnToPlayStart,
    seek,
    getCurrentFrame,
    isPlaying,
    hasPlayed,
    isBuffering,
    toggle,
    setPlaybackRate,
    getPlaybackRate,
  ])

  return returnValue
}
