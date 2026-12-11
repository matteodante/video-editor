import { useState, useEffect, useRef, useCallback } from 'react'
import { getResolvedPlaybackFrame, usePlaybackStore } from '@/shared/state/playback'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'

interface TimecodeDisplayProps {
  fps: number
  totalFrames: number
}

export function TimecodeDisplay({ fps, totalFrames }: TimecodeDisplayProps) {
  const [showFrames, setShowFrames] = useState(false)
  const currentTimeRef = useRef<HTMLSpanElement>(null)
  const frameDigits = Math.max(totalFrames.toString().length, 1)
  const lastFrame = Math.max(0, totalFrames - 1)
  const timecodeDigits = formatTimecodeCompact(lastFrame, fps).length
  const reservedCharWidth = Math.max(frameDigits, timecodeDigits)
  const reservedDisplayWidth = `calc(${reservedCharWidth * 2 + 1}ch + 0.75rem)`

  const showFramesRef = useRef(showFrames)
  showFramesRef.current = showFrames
  const fpsRef = useRef(fps)
  fpsRef.current = fps
  const totalFramesRef = useRef(totalFrames)
  totalFramesRef.current = totalFrames

  const formatFrameNumber = useCallback((frame: number) => {
    const maxDigits = Math.max(totalFramesRef.current.toString().length, 1)
    return frame.toString().padStart(maxDigits, '0')
  }, [])

  const getVisibleFrame = useCallback(() => {
    const playbackState = usePlaybackStore.getState()
    return getResolvedPlaybackFrame({
      currentFrame: playbackState.currentFrame,
      currentFrameEpoch: playbackState.currentFrameEpoch,
      previewFrame: playbackState.previewFrame,
      previewFrameEpoch: playbackState.previewFrameEpoch,
      isPlaying: playbackState.isPlaying,
      displayedFrame: usePreviewBridgeStore.getState().displayedFrame,
    })
  }, [])

  useEffect(() => {
    const updateDisplay = (frame: number) => {
      if (!currentTimeRef.current) return
      currentTimeRef.current.textContent = showFramesRef.current
        ? formatFrameNumber(frame)
        : formatTimecodeCompact(frame, fpsRef.current)
    }

    updateDisplay(getVisibleFrame())

    const syncDisplay = () => {
      updateDisplay(getVisibleFrame())
    }

    const unsubscribePlayback = usePlaybackStore.subscribe(syncDisplay)
    const unsubscribePreviewBridge = usePreviewBridgeStore.subscribe(syncDisplay)

    return () => {
      unsubscribePlayback()
      unsubscribePreviewBridge()
    }
  }, [formatFrameNumber, getVisibleFrame])

  useEffect(() => {
    if (!currentTimeRef.current) return
    const frame = getVisibleFrame()
    currentTimeRef.current.textContent = showFrames
      ? formatFrameNumber(frame)
      : formatTimecodeCompact(frame, fps)
  }, [showFrames, fps, formatFrameNumber, getVisibleFrame])

  return (
    <button
      type="button"
      data-testid="program-time"
      className="inline-flex min-w-0 max-w-full items-center gap-1 bg-transparent p-0 font-mono text-[11px] tabular-nums text-left transition-colors select-none text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring rounded-sm whitespace-nowrap"
      style={{ maxWidth: reservedDisplayWidth }}
      onClick={() => setShowFrames((prev) => !prev)}
    >
      <span ref={currentTimeRef} className="text-primary font-semibold">
        {showFrames
          ? formatFrameNumber(getVisibleFrame())
          : formatTimecodeCompact(getVisibleFrame(), fps)}
      </span>
      <span className="hidden @min-[420px]:inline text-muted-foreground">/</span>
      <span className="hidden @min-[420px]:inline">
        {showFrames ? formatFrameNumber(lastFrame) : formatTimecodeCompact(lastFrame, fps)}
      </span>
    </button>
  )
}
