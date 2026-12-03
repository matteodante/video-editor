import { exactSpeed, floorScaledFrames, frameToSeconds, toRate } from '@/studio/time'
import {
  clipSourcePosition,
  normalizeSourceRemainder,
  type SourceRemainder,
  type SpeedCurve,
} from '@/studio/speed'

function sourceFrameOf(
  trimBefore: number,
  sourceFps: number,
  localFrame: number,
  playbackRate: number,
  timelineFps: number,
  isReversed: boolean,
  reverseSourceEnd: number | undefined,
  speedCurve: SpeedCurve | undefined,
  sourceFrameOffset: SourceRemainder | undefined,
): number {
  const sourceRate = toRate(sourceFps)
  const projectRate = toRate(timelineFps)
  const trimFrame = Math.max(0, Math.floor(trimBefore))
  if (isReversed) {
    const advance = floorScaledFrames(localFrame, exactSpeed(playbackRate), sourceRate, projectRate)
    const sourceEnd = Math.max(0, Math.floor(reverseSourceEnd ?? trimFrame))
    return Math.max(0, sourceEnd - 1 - advance)
  }
  if (localFrame < 0) {
    return (
      trimFrame + floorScaledFrames(localFrame, exactSpeed(playbackRate), sourceRate, projectRate)
    )
  }
  return clipSourcePosition(
    {
      sourceStart: trimFrame,
      sourceFps,
      speed: playbackRate,
      speedCurve,
      sourceFrameOffset,
    },
    localFrame,
    projectRate,
  ).frame
}

export function getVideoTargetTimeSeconds(
  safeTrimBefore: number,
  sourceFps: number,
  sequenceLocalFrame: number,
  playbackRate: number,
  timelineFps: number,
  sequenceFrameOffset: number = 0,
  isReversed: boolean = false,
  reverseSourceEnd?: number,
  speedCurve?: SpeedCurve,
  sourceFrameOffset?: SourceRemainder,
): number {
  const sourceFrame = sourceFrameOf(
    safeTrimBefore,
    sourceFps,
    sequenceLocalFrame - sequenceFrameOffset,
    playbackRate,
    timelineFps,
    isReversed,
    reverseSourceEnd,
    speedCurve,
    sourceFrameOffset,
  )
  return frameToSeconds(toRate(sourceFps), sourceFrame)
}

export function getAudioTargetTimeSeconds(
  trimBefore: number,
  sourceFps: number,
  sequenceLocalFrame: number,
  playbackRate: number,
  timelineFps: number,
  isReversed: boolean = false,
  reverseSourceEnd?: number,
  speedCurve?: SpeedCurve,
  sourceFrameOffset: number = 0,
): number {
  const sourceFrame = sourceFrameOf(
    trimBefore,
    sourceFps,
    sequenceLocalFrame,
    playbackRate,
    timelineFps,
    isReversed,
    reverseSourceEnd,
    speedCurve,
    normalizeSourceRemainder(sourceFrameOffset),
  )
  return frameToSeconds(toRate(sourceFps), sourceFrame)
}
