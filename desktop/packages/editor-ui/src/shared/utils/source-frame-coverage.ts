import { planMotionBlur, restrictToSourceRange, type MotionBlurSettings } from '@/studio/motion-blur'
import { clipSourcePosition, MAX_CURVE_SPEED, type ClipTiming } from '@/studio/speed'
import { rateValue, toRate } from '@/studio/time'
import {
  hasActiveTimeRemap,
  resolveCoveringMediaPieceIndex,
  type MediaJobRangeLike,
  type MediaPieceSpanLike,
} from './media-utils'

type SourceClip = ClipTiming & {
  readonly sourceDuration?: number
  readonly motionBlur?: MotionBlurSettings
}

// Inclusive sample indices. Each wrapper maps them monotonically to local frames,
// preserving gaps and rounding at every nesting level without expanding the export.
export type FrameSamples = readonly [first: number, last: number, frameAt?: (index: number) => number]

function lowerBound(lo: number, hi: number, before: (index: number) => boolean) {
  while (lo < hi) {
    const mid = lo + Math.floor((hi - lo) / 2)
    if (before(mid)) lo = mid + 1
    else hi = mid
  }
  return lo
}

export function clipFrameSamples(
  [first, last, frameAt]: FrameSamples,
  item: { readonly from?: unknown; readonly durationInFrames?: number },
): FrameSamples | null {
  const from = typeof item.from === 'number' && Number.isSafeInteger(item.from) ? item.from : 0
  const duration = item.durationInFrames
  if (!duration || !Number.isSafeInteger(duration) || duration <= 0) return null
  if (!frameAt) {
    const start = Math.max(0, first - from)
    const end = Math.min(duration - 1, last - from)
    return start <= end ? [start, end] : null
  }
  const start = lowerBound(first, last + 1, i => frameAt(i) < from)
  const end = lowerBound(start, last + 1, i => frameAt(i) < from + duration)
  return start < end ? [start, end - 1, i => frameAt(i) - from] : null
}

export function compositionFrameSamples(
  [first, last, frameAt]: FrameSamples,
  item: ClipTiming & { readonly id?: unknown; readonly timeRemap?: unknown },
  fps: number,
  compFps: number,
  keyframes?: readonly unknown[],
): FrameSamples {
  if (hasActiveTimeRemap(item, keyframes)) return [0, Number.POSITIVE_INFINITY]
  const sourceFps = item.sourceFps ?? compFps
  const parent = toRate(fps)
  const source = toRate(sourceFps)
  const speed = item.speed ?? 1
  const timing = { ...item, sourceFps, isReversed: false }
  // Rust precomp::natural_frame uses exact fractional timing only for a split anchor.
  const nestedFrame = (i: number) => {
    const local = frameAt ? frameAt(i) : i
    if (item.sourceFrameOffset) return clipSourcePosition(timing, local, parent).frame
    return (item.sourceStart ?? 0) + Math.trunc(local * speed * source.num * parent.den / (source.den * parent.num))
  }
  return [first, last, nestedFrame]
}

/** Source frames decoded by Rust source_frame / plan_retime_frames, including flow neighbors across cuts. */
export function sourceFrameCoverage(clip: SourceClip, fps: number, ...[first, last, frameAt = i => i]: FrameSamples) {
  const projectRate = toRate(fps)
  const count = clip.sourceDuration && clip.sourceDuration >= 1 ? Math.floor(clip.sourceDuration) : 1_000_000_000
  const clamp = (frame: number) => Math.min(count - 1, Math.max(0, frame))
  const center = (index: number) => clamp(clipSourcePosition(clip, frameAt(index), projectRate).frame)
  const blur = clip.isReversed ? undefined : clip.motionBlur
  function reads(index: number) {
    if (!blur) {
      const frame = center(index)
      return { min: frame, max: frame }
    }
    const plan = planMotionBlur({ ...blur, clip, projectRate, timelineFrame: frameAt(index) })
    const samples = restrictToSourceRange(plan.samples, count)
    const flow = plan.flowPhase !== undefined && samples.length === 2
    const neighbor = blur.shutterDegrees > 0 && !flow && samples[0]!.extent > 0 ? 1 : 0
    return {
      min: clamp(samples[0]!.sourceFrame - neighbor),
      max: clamp(samples.at(-1)!.sourceFrame + neighbor),
    }
  }

  // A ramp can widen the shutter abruptly. Search by monotonic position, then test only
  // nearby samples within half a shutter plus rounding and the vector-blur neighbor.
  const maxSpeed = clip.speedCurve ? MAX_CURVE_SPEED : clip.speed ?? 1
  const step = maxSpeed * rateValue(toRate(clip.sourceFps ?? fps)) / rateValue(projectRate)
  const reach = blur ? Math.ceil(step * blur.shutterDegrees / 720) + 2 : 0
  function firstUse(start: number, end: number): number | null {
    if (end <= start || start >= count || end <= 0) return null
    const lo = lowerBound(first, last + 1, i => clip.isReversed ? center(i) >= end + reach : center(i) < start - reach)
    for (let i = lo; i <= last; i = nextSample(i)) {
      const { min, max } = reads(i)
      if (max >= start && min < end) return frameAt(i)
      if (!blur || center(i) >= end + reach) break
    }
    return null
  }

  // A slow wrapper can repeat the same local shutter plan for many export frames.
  function nextSample(i: number, direction: 1 | -1 = 1) {
    const next = i + direction
    if (next < first || next > last) return next
    const frame = frameAt(i)
    if (frameAt(next) !== frame) return next
    return direction === 1
      ? lowerBound(next, last + 1, j => frameAt(j) === frame)
      : lowerBound(first, i, j => frameAt(j) < frame) - 1
  }

  const low = clip.isReversed ? last : first
  const high = clip.isReversed ? first : last
  let startFrame = reads(low).min
  let endFrame = reads(high).max + 1
  if (blur && clip.speedCurve) {
    for (let i = nextSample(first); i <= last && center(i) - reach < startFrame; i = nextSample(i)) {
      startFrame = Math.min(startFrame, reads(i).min)
    }
    for (let i = nextSample(last, -1); i >= first && center(i) + reach >= endFrame; i = nextSample(i, -1)) {
      endFrame = Math.max(endFrame, reads(i).max + 1)
    }
  }
  return { startFrame, endFrame, firstUse }
}

/** Split at pass boundaries before testing coverage so a skipped winner cannot hide a valid sibling. */
export function activeMediaPieceSpans<P extends MediaPieceSpanLike>(
  pieces: readonly P[],
  ranges: readonly MediaJobRangeLike[],
  coverage: ReturnType<typeof sourceFrameCoverage>,
) {
  const boundaries = new Set<number>([coverage.startFrame, coverage.endFrame])
  for (const piece of pieces) {
    boundaries.add(piece.startFrame)
    boundaries.add(piece.startFrame + piece.frames)
  }
  for (const range of ranges) {
    boundaries.add(range.startFrame)
    boundaries.add(range.endFrame)
  }
  const points = [...boundaries].sort((a, b) => a - b)
  const spans: Array<{ piece: P; startFrame: number; endFrame: number }> = []
  for (let i = 1; i < points.length; i++) {
    const startFrame = points[i - 1]!
    const endFrame = points[i]!
    if (startFrame < coverage.startFrame || endFrame > coverage.endFrame) continue
    const winner = resolveCoveringMediaPieceIndex(pieces, ranges, startFrame)
    if (winner === null || coverage.firstUse(startFrame, endFrame) === null) continue
    const piece = pieces[winner]!
    const previous = spans.at(-1)
    if (previous?.piece === piece && previous.endFrame === startFrame) previous.endFrame = endFrame
    else spans.push({ piece, startFrame, endFrame })
  }
  return spans
}
