import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { getNiceTickStep } from './dopesheet-helpers'

export interface DopesheetRulerTickLayout {
  firstMajorFrame: number
  lastMajorFrame: number
  majorStepFrames: number
  minorStepFrames: number
}

export function getDopesheetRulerTickLayout({
  scrollLeft,
  viewportWidth,
  pixelsPerSecond,
  fps,
}: {
  scrollLeft: number
  viewportWidth: number
  pixelsPerSecond: number
  fps: number
}): DopesheetRulerTickLayout {
  const safePixelsPerSecond = Math.max(pixelsPerSecond, 0.001)
  const safeFps = Math.max(fps, 1)
  const startFrame = (scrollLeft / safePixelsPerSecond) * safeFps
  const endFrame = ((scrollLeft + viewportWidth) / safePixelsPerSecond) * safeFps
  const majorStepFrames = getNiceTickStep(Math.max(1, endFrame - startFrame))

  return {
    firstMajorFrame: Math.floor(startFrame / majorStepFrames) * majorStepFrames,
    lastMajorFrame: Math.ceil(endFrame / majorStepFrames) * majorStepFrames,
    majorStepFrames,
    minorStepFrames: majorStepFrames / 4,
  }
}

export function formatDopesheetRulerCanvasLabel(
  frame: number,
  fps: number,
  rulerUnit: 'frames' | 'seconds',
): string {
  if (rulerUnit === 'frames' || fps <= 0) return String(Math.round(frame))

  return formatTimecodeCompact(Math.max(0, Math.round(frame)), fps)
}
