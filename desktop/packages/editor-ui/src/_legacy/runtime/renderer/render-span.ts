import type { CompositionItem, TimelineItem, VideoItem } from '@/types/timeline'
import { exactSpeed, floorScaledFrames, frameToSeconds, toRate } from '@/studio/time'
import { clipSourcePosition, type SpeedCurve } from '@/studio/speed'
import { timelineToSourceFrames } from '@/_legacy/runtime/renderer/deps/timeline-frame-contract'

interface ActiveTransitionSpan {
  transitionStart: number
  transitionEnd: number
}

export interface SourceTimeRamp {
  anchor: 'start' | 'end'
  slope: number
  rampStart: number
  rampEnd: number
}

export interface RenderTimelineSpan {
  from: number
  durationInFrames: number
  sourceStart?: number
  sourceTimeRamp?: SourceTimeRamp
  speedCurve?: SpeedCurve
}

interface TransitionParticipantFrameWindow {
  from: number
  durationInFrames: number
}

function isSourceTimedItem(item: TimelineItem): item is TimelineItem & {
  type: 'video' | 'audio' | 'composition'
  sourceStart?: number
  trimStart?: number
  offset?: number
  sourceFps?: number
  speed?: number
} {
  return item.type === 'video' || item.type === 'audio' || item.type === 'composition'
}

function getSourceTimedItemStart(
  item: TimelineItem & {
    sourceStart?: number
    trimStart?: number
    offset?: number
  },
): number {
  return item.sourceStart ?? item.trimStart ?? item.offset ?? 0
}

function getSpeedCurveOf(item: TimelineItem): SpeedCurve | undefined {
  if (item.type !== 'video' && item.type !== 'audio') return undefined
  if (item.isReversed === true) return undefined
  return item.speedCurve
}

export function getItemRenderTimelineSpan(item: TimelineItem): RenderTimelineSpan {
  const speedCurve = getSpeedCurveOf(item)
  return {
    from: item.from,
    durationInFrames: item.durationInFrames,
    ...(isSourceTimedItem(item) ? { sourceStart: getSourceTimedItemStart(item) } : {}),
    ...(speedCurve !== undefined ? { speedCurve } : {}),
  }
}

export function getRenderTimelineSourceStart(
  item: TimelineItem,
  span?: RenderTimelineSpan,
): number {
  if (!isSourceTimedItem(item)) {
    return 0
  }
  return span?.sourceStart ?? getSourceTimedItemStart(item)
}

export function resolveCompositionSourceFrame(
  item: CompositionItem,
  frame: number,
  parentFps: number,
  subCompositionFps: number,
  span: RenderTimelineSpan = getItemRenderTimelineSpan(item),
): number {
  return (
    getRenderTimelineSourceStart(item, span) +
    timelineToSourceFrames(
      frame - span.from,
      item.speed ?? 1,
      parentFps,
      item.sourceFps ?? subCompositionFps,
    )
  )
}

export function applyRenderTimelineSpan<TItem extends TimelineItem>(
  item: TItem,
  span?: RenderTimelineSpan,
): TItem {
  if (!span) {
    return item
  }

  const hasSameTimelineWindow =
    item.from === span.from && item.durationInFrames === span.durationInFrames
  const nextSourceStart = getRenderTimelineSourceStart(item, span)
  const currentSourceStart = isSourceTimedItem(item) ? getSourceTimedItemStart(item) : undefined
  const hasSameSourceAnchor = currentSourceStart === nextSourceStart

  if (hasSameTimelineWindow && hasSameSourceAnchor) {
    return item
  }

  return {
    ...item,
    from: span.from,
    durationInFrames: span.durationInFrames,
    ...(isSourceTimedItem(item) ? { sourceStart: nextSourceStart } : {}),
  }
}

function resolveTransitionParticipantFrameWindow<TItem extends TimelineItem>(
  clip: TItem,
  activeTransition: ActiveTransitionSpan,
): TransitionParticipantFrameWindow {
  const beforeFrames = Math.max(0, clip.from - activeTransition.transitionStart)
  const clipEnd = clip.from + clip.durationInFrames
  const afterFrames = Math.max(0, activeTransition.transitionEnd - clipEnd)

  return {
    from: clip.from - beforeFrames,
    durationInFrames: clip.durationInFrames + beforeFrames + afterFrames,
  }
}

function getTransitionParticipantSourceStart<TItem extends TimelineItem>(
  clip: TItem,
  transitionWindow: TransitionParticipantFrameWindow,
  fps: number,
): number | undefined {
  if (!isSourceTimedItem(clip)) {
    return undefined
  }

  const beforeFrames = Math.max(0, clip.from - transitionWindow.from)
  if (beforeFrames <= 0) {
    return getSourceTimedItemStart(clip)
  }

  const sourceStart = getSourceTimedItemStart(clip)
  const speed = clip.speed ?? 1
  const sourceFps = clip.sourceFps ?? fps
  const prerollSourceFrames = timelineToSourceFrames(beforeFrames, speed, fps, sourceFps)
  return Math.max(0, sourceStart - prerollSourceFrames)
}

export function resolveTransitionRenderTimelineSpan<TItem extends TimelineItem>(
  clip: TItem,
  activeTransition: ActiveTransitionSpan,
  fps: number,
  sourceTimeRamp?: SourceTimeRamp,
): RenderTimelineSpan {
  const transitionWindow = resolveTransitionParticipantFrameWindow(clip, activeTransition)
  const sourceStart = getTransitionParticipantSourceStart(clip, transitionWindow, fps)
  const speedCurve = getSpeedCurveOf(clip)
  return {
    from: transitionWindow.from,
    durationInFrames: transitionWindow.durationInFrames,
    ...(sourceStart !== undefined ? { sourceStart } : {}),
    ...(speedCurve !== undefined ? { speedCurve } : {}),
    ...(sourceTimeRamp ? { sourceTimeRamp } : {}),
  }
}

const A_A_DEFAULT_RAMP_SLOPE = 0.5

export function isAAContinuousSplit(
  leftClip: TimelineItem,
  rightClip: TimelineItem,
  fps: number,
): boolean {
  if (leftClip.type !== 'video' || rightClip.type !== 'video') return false
  if (!leftClip.mediaId || leftClip.mediaId !== rightClip.mediaId) return false
  if (leftClip.isReversed || rightClip.isReversed) return false
  const leftSourceStart = leftClip.sourceStart ?? leftClip.trimStart ?? leftClip.offset ?? 0
  const rightSourceStart = rightClip.sourceStart ?? rightClip.trimStart ?? rightClip.offset ?? 0
  const speed = leftClip.speed ?? 1
  const sourceFps = leftClip.sourceFps ?? fps
  const leftSourceFrames = (leftClip.durationInFrames * speed * sourceFps) / fps
  const leftNaturalSourceEnd = leftSourceStart + leftSourceFrames
  return Math.abs(leftNaturalSourceEnd - rightSourceStart) < 0.5
}

export function resolveAATransitionRamps(
  leftClip: TimelineItem,
  rightClip: TimelineItem,
  activeTransition: ActiveTransitionSpan,
  fps: number,
): { left: SourceTimeRamp; right: SourceTimeRamp } | null {
  if (!isAAContinuousSplit(leftClip, rightClip, fps)) return null
  const common = {
    slope: A_A_DEFAULT_RAMP_SLOPE,
    rampStart: activeTransition.transitionStart,
    rampEnd: activeTransition.transitionEnd,
  }
  return {
    left: { anchor: 'start', ...common },
    right: { anchor: 'end', ...common },
  }
}

export function getSourceFrameRampOffset(ramp: SourceTimeRamp, frame: number): number {
  if (frame < ramp.rampStart || frame > ramp.rampEnd) return 0
  const t = ramp.anchor === 'start' ? frame - ramp.rampStart : frame - ramp.rampEnd
  return ramp.slope * t
}

export function isFrameInsideSourceTimeRamp(ramp: SourceTimeRamp, frame: number): boolean {
  return frame >= ramp.rampStart && frame <= ramp.rampEnd
}

export function resolveVideoRenderSourceTimeSeconds(
  item: VideoItem,
  renderSpan: RenderTimelineSpan,
  frame: number,
  fps: number,
  sourceFrameOffset = 0,
): number {
  const localFrame = frame - renderSpan.from
  const clipFrame = localFrame - (item.from - renderSpan.from)
  const sourceFps = item.sourceFps ?? fps
  const speed = item.speed ?? 1
  const sourceRate = toRate(sourceFps)
  const projectRate = toRate(fps)
  const sourceStart = Math.max(0, Math.floor(getRenderTimelineSourceStart(item, renderSpan)))
  const advance = floorScaledFrames(localFrame, exactSpeed(speed), sourceRate, projectRate)
  const sourceFramesNeeded = timelineToSourceFrames(item.durationInFrames, speed, fps, sourceFps)
  const reverseSourceEnd = Math.floor(item.sourceEnd ?? sourceStart + sourceFramesNeeded)
  const rampOffsetSourceFrames =
    renderSpan.sourceTimeRamp && !item.isReversed
      ? getSourceFrameRampOffset(renderSpan.sourceTimeRamp, frame)
      : 0
  const forwardFrame =
    clipFrame >= 0 ? clipSourcePosition(item, clipFrame, projectRate).frame : sourceStart + advance
  const unclampedSourceFrame = item.isReversed
    ? reverseSourceEnd - 1 - advance - sourceFrameOffset
    : forwardFrame + sourceFrameOffset + rampOffsetSourceFrames
  const clampedToStart = Math.max(0, unclampedSourceFrame)
  const sourceFrame =
    item.sourceDuration === undefined ||
    !Number.isFinite(item.sourceDuration) ||
    item.sourceDuration <= 0
      ? clampedToStart
      : Math.min(clampedToStart, Math.max(0, Math.floor(item.sourceDuration) - 1))
  return frameToSeconds(sourceRate, Math.floor(sourceFrame))
}
