import { clipSourcePosition, type ClipTiming } from '@/studio/speed'
import { ceilFraction, fractionToNumber, type Rate } from '@/studio/time'
import { isShutterDegrees, MAX_SHUTTER_DEGREES } from './settings'
import type { ShutterDegrees, SmoothSlowMotion } from './types'

export interface MotionBlurSample {
  readonly sourceFrame: number
  readonly weight: number
  readonly extent: number
}

export interface MotionBlurPlan {
  readonly startFrame: number
  readonly endFrame: number
  readonly frameCount: number
  readonly samples: readonly MotionBlurSample[]
  readonly flowPhase?: number
}

interface SourceFrameSpan {
  readonly startFrame: number
  readonly endFrame: number
}

export interface MotionBlurQuery {
  clip: ClipTiming
  timelineFrame: number
  projectRate: Rate
  shutterDegrees: ShutterDegrees
  smoothSlowMotion?: SmoothSlowMotion
}

function shutterFraction(shutterDegrees: ShutterDegrees): number {
  if (!isShutterDegrees(shutterDegrees)) {
    throw new RangeError(
      `planMotionBlur: shutterDegrees must be a number in [0, 360], got ${String(shutterDegrees)}`,
    )
  }
  return shutterDegrees / MAX_SHUTTER_DEGREES
}

function assertSpan(functionName: string, span: SourceFrameSpan): void {
  const { startFrame, endFrame } = span
  if (!Number.isFinite(startFrame) || !Number.isFinite(endFrame)) {
    throw new RangeError(
      `${functionName}: the span must be finite, got [${startFrame}, ${endFrame})`,
    )
  }
  if (!(endFrame > startFrame)) {
    throw new RangeError(
      `${functionName}: the span must be non-empty, got [${startFrame}, ${endFrame})`,
    )
  }
}

export function motionBlurFrameCount(span: SourceFrameSpan): number {
  assertSpan('motionBlurFrameCount', span)
  return Math.ceil(span.endFrame) - Math.floor(span.startFrame)
}

function slowMotionBlend(position: number, first: number, extent: number): MotionBlurSample[] {
  const t = position - first
  if (t <= 1e-6) return [{ sourceFrame: first, weight: 1, extent }]
  if (t >= 1 - 1e-6) return [{ sourceFrame: first + 1, weight: 1, extent }]
  return [
    { sourceFrame: first, weight: 1 - t, extent },
    { sourceFrame: first + 1, weight: t, extent },
  ]
}

export function planMotionBlur(query: MotionBlurQuery): MotionBlurPlan {
  const fraction = shutterFraction(query.shutterDegrees)
  if (!Number.isSafeInteger(query.timelineFrame) || query.timelineFrame < 0) {
    throw new RangeError(
      `planMotionBlur: timelineFrame must be an integer >= 0, got ${query.timelineFrame}`,
    )
  }
  const start = clipSourcePosition(query.clip, query.timelineFrame, query.projectRate)
  const end = clipSourcePosition(query.clip, query.timelineFrame + 1, query.projectRate)
  const startFrame = fractionToNumber(start.position)
  const endFrame = fractionToNumber(end.position)
  assertSpan('planMotionBlur', { startFrame, endFrame })
  const firstFrame = start.frame
  const lastFrame = Number(ceilFraction(end.position)) - 1
  const frameCount = lastFrame - firstFrame + 1
  const duration = fraction * (endFrame - startFrame)
  if (query.smoothSlowMotion !== undefined && endFrame - startFrame < 1) {
    const samples = slowMotionBlend(startFrame, firstFrame, duration)
    const flowPhase =
      query.smoothSlowMotion === 'optical-flow' && samples.length === 2 ? samples[1]!.weight : undefined
    return { startFrame, endFrame, frameCount, samples, ...(flowPhase !== undefined ? { flowPhase } : {}) }
  }
  if (duration === 0) return { startFrame, endFrame, frameCount, samples: [{ sourceFrame: firstFrame, weight: 1, extent: 0 }] }
  // Rust plan_motion_blur centers the shutter and each source frame on its sample instant.
  const open = startFrame - duration / 2
  const close = startFrame + duration / 2
  const overlaps: Array<{ sourceFrame: number; overlap: number }> = []
  for (let sourceFrame = Math.floor(open + 0.5); sourceFrame < Math.ceil(close + 0.5); sourceFrame++) {
    const overlap = Math.min(sourceFrame + 0.5, close) - Math.max(sourceFrame - 0.5, open)
    if (overlap > 1e-12) overlaps.push({ sourceFrame, overlap })
  }
  if (!overlaps.length) overlaps.push({ sourceFrame: Math.round(startFrame), overlap: duration })
  const total = overlaps.reduce((sum, entry) => sum + entry.overlap, 0)
  const samples = overlaps.map(({ sourceFrame, overlap }) => ({ sourceFrame, weight: overlap / total, extent: overlap }))
  return { startFrame, endFrame, frameCount, samples }
}
