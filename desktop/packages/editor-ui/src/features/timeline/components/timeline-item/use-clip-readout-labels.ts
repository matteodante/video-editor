import { useMemo } from 'react'
import { formatSignedFrameDelta, formatTimecodeCompact } from '@/shared/utils/time-utils'
import { pixelsToFrameNow } from '../../utils/zoom-conversions'

export interface ClipTrimInfoLabel {
  delta: string
  duration: string
  side: 'start' | 'end'
}

export interface ClipReadoutLabelsInput {
  fps: number
  isTrimming: boolean
  trimHandle: 'start' | 'end' | null
  trimDelta: number
  visualWidthFrames: number
  isDragging: boolean
  dragOffsetX: number
}

export interface ClipReadoutLabels {
  trimInfoLabel: ClipTrimInfoLabel | null
  moveInfoLabel: string | null
}

export function useClipReadoutLabels({
  fps,
  isTrimming,
  trimHandle,
  trimDelta,
  visualWidthFrames,
  isDragging,
  dragOffsetX,
}: ClipReadoutLabelsInput): ClipReadoutLabels {
  const trimInfoLabel = useMemo<ClipTrimInfoLabel | null>(() => {
    if (!isTrimming || !trimHandle) return null

    const durationDelta = trimHandle === 'start' ? -trimDelta : trimDelta
    return {
      delta: formatSignedFrameDelta(durationDelta, fps),
      duration: formatTimecodeCompact(Math.round(visualWidthFrames), fps),
      side: trimHandle,
    }
  }, [fps, isTrimming, trimDelta, trimHandle, visualWidthFrames])

  const moveInfoLabel = useMemo(() => {
    if (!isDragging) return null

    const frameDelta = pixelsToFrameNow(dragOffsetX)
    if (frameDelta === 0) return null

    return formatSignedFrameDelta(frameDelta, fps)
  }, [dragOffsetX, fps, isDragging])

  return { trimInfoLabel, moveInfoLabel }
}
