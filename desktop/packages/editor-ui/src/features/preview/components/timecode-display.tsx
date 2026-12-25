import { useState, useEffect, useRef, useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { formatHotkeyBinding } from '@/config/hotkeys'
import { useResolvedHotkeys } from '@/features/preview/deps/settings'
import {
  getResolvedPlaybackFrame,
  subscribeGoToTimeFocus,
  usePlaybackStore,
} from '@/shared/state/playback'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { formatTimecodeCompact, parseGoToTimeInput } from '@/shared/utils/time-utils'

interface TimecodeDisplayProps {
  fps: number
  totalFrames: number
}

export function TimecodeDisplay({ fps, totalFrames }: TimecodeDisplayProps) {
  const { t } = useTranslation()
  const hotkeys = useResolvedHotkeys()
  const [showFrames, setShowFrames] = useState(false)
  const [isEditing, setIsEditing] = useState(false)
  const [draft, setDraft] = useState('')
  const [isInvalid, setIsInvalid] = useState(false)
  const currentTimeRef = useRef<HTMLSpanElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const isEditingRef = useRef(isEditing)
  isEditingRef.current = isEditing

  const frameDigits = Math.max(totalFrames.toString().length, 1)
  const lastFrame = Math.max(0, totalFrames - 1)
  const timecodeDigits = formatTimecodeCompact(lastFrame, fps).length
  const reservedCharWidth = Math.max(frameDigits, timecodeDigits)
  const reservedDisplayWidth = `calc(${reservedCharWidth * 2 + 3}ch + 1.5rem)`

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

  const formatCurrent = useCallback(
    (frame: number) =>
      showFramesRef.current
        ? formatFrameNumber(frame)
        : formatTimecodeCompact(frame, fpsRef.current),
    [formatFrameNumber],
  )

  const beginEditing = useCallback(() => {
    const frame = getVisibleFrame()
    setDraft(formatCurrent(frame))
    setIsInvalid(false)
    setIsEditing(true)
  }, [formatCurrent, getVisibleFrame])

  useEffect(() => {
    if (!isEditing) return
    const input = inputRef.current
    if (!input) return
    input.focus()
    input.select()
  }, [isEditing])

  useEffect(() => subscribeGoToTimeFocus(beginEditing), [beginEditing])

  useEffect(() => {
    const updateDisplay = (frame: number) => {
      if (isEditingRef.current || !currentTimeRef.current) return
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
    if (isEditing || !currentTimeRef.current) return
    const frame = getVisibleFrame()
    currentTimeRef.current.textContent = showFrames
      ? formatFrameNumber(frame)
      : formatTimecodeCompact(frame, fps)
  }, [showFrames, fps, isEditing, formatFrameNumber, getVisibleFrame])

  const commitDraft = useCallback(() => {
    const targetFrame = parseGoToTimeInput(draft, fpsRef.current, lastFrame)
    if (targetFrame === null) {
      setIsInvalid(true)
      return
    }
    usePlaybackStore.getState().pause()
    usePlaybackStore.getState().setCurrentFrame(targetFrame)
    setIsInvalid(false)
    setIsEditing(false)
  }, [draft, lastFrame])

  const cancelEditing = useCallback(() => {
    setIsInvalid(false)
    setIsEditing(false)
  }, [])

  const toggleShowFrames = useCallback(() => {
    setShowFrames((prev) => !prev)
  }, [])

  const goToTimeHotkey = formatHotkeyBinding(hotkeys.GO_TO_TIME)
  const goToTimeTooltip = goToTimeHotkey
    ? `${t('preview.timecode.goToTimeTooltip')} (${goToTimeHotkey})`
    : t('preview.timecode.goToTimeTooltip')
  const toggleFormatTooltip = showFrames
    ? t('preview.timecode.switchToTimecode')
    : t('preview.timecode.switchToFrames')

  return (
    <div
      data-testid="program-time"
      className="inline-flex min-w-0 max-w-full items-center gap-1 font-mono text-[11px] tabular-nums select-none text-muted-foreground whitespace-nowrap"
      style={{ maxWidth: reservedDisplayWidth }}
    >
      {isEditing ? (
        <input
          ref={inputRef}
          type="text"
          data-testid="go-to-time-input"
          aria-label={t('preview.timecode.goToTimeInput')}
          aria-invalid={isInvalid || undefined}
          value={draft}
          onChange={(e) => {
            setDraft(e.target.value)
            if (isInvalid) setIsInvalid(false)
          }}
          onBlur={cancelEditing}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              e.stopPropagation()
              commitDraft()
              return
            }
            if (e.key === 'Escape') {
              e.preventDefault()
              e.stopPropagation()
              cancelEditing()
            }
          }}
          style={{ width: `${Math.max(reservedCharWidth + 1, 8)}ch` }}
          className={`h-5 rounded-sm border bg-background px-1 font-mono text-[11px] font-semibold tabular-nums text-primary outline-none ${
            isInvalid
              ? 'border-destructive ring-1 ring-destructive'
              : 'border-primary ring-1 ring-primary/40'
          }`}
        />
      ) : (
        <button
          type="button"
          data-testid="program-time-current"
          aria-label={t('preview.timecode.goToTimeTooltip')}
          data-tooltip={goToTimeTooltip}
          onClick={beginEditing}
          className="inline-flex items-center bg-transparent p-0 font-mono text-[11px] font-semibold tabular-nums text-primary transition-colors hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring rounded-sm cursor-text"
        >
          <span ref={currentTimeRef}>
            {showFrames
              ? formatFrameNumber(getVisibleFrame())
              : formatTimecodeCompact(getVisibleFrame(), fps)}
          </span>
        </button>
      )}
      <span className="hidden @min-[420px]:inline text-muted-foreground">/</span>
      <button
        type="button"
        data-testid="program-time-total"
        aria-label={toggleFormatTooltip}
        data-tooltip={toggleFormatTooltip}
        onClick={toggleShowFrames}
        className="hidden @min-[420px]:inline bg-transparent p-0 font-mono text-[11px] tabular-nums text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring rounded-sm cursor-pointer"
      >
        {showFrames ? formatFrameNumber(lastFrame) : formatTimecodeCompact(lastFrame, fps)}
      </button>
      <button
        type="button"
        data-testid="program-time-mode-fallback"
        aria-label={toggleFormatTooltip}
        data-tooltip={toggleFormatTooltip}
        onClick={toggleShowFrames}
        className="inline-flex @min-[420px]:hidden items-center rounded border border-border/70 px-1 text-[9px] leading-tight text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring cursor-pointer"
      >
        {showFrames ? 'F' : 'TC'}
      </button>
    </div>
  )
}
