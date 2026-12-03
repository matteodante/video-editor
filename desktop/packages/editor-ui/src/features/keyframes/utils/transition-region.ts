import type { Transition } from '@/types/transition'
import type { TimelineItem } from '@/types/timeline'
import {
  calculateTransitionPortions,
  solveClipTransitionPressure,
} from '@/shared/timeline/transitions/transition-planner'

export interface BlockedFrameRange {
  start: number
  end: number
  transition: Transition
  role: 'outgoing' | 'incoming'
}

export function getTransitionBlockedRanges(
  clipId: string,
  clip: Pick<TimelineItem, 'durationInFrames'>,
  transitions: Transition[],
): BlockedFrameRange[] {
  const blockedRanges: BlockedFrameRange[] = []
  let incomingTransition: Transition | undefined
  let outgoingTransition: Transition | undefined
  let incomingPortion = 0
  let outgoingPortion = 0

  for (const transition of transitions) {
    if (transition.leftClipId === clipId) {
      const portions = calculateTransitionPortions(
        transition.durationInFrames,
        transition.alignment,
      )
      outgoingTransition = transition
      outgoingPortion = portions.leftPortion
    }

    if (transition.rightClipId === clipId) {
      const portions = calculateTransitionPortions(
        transition.durationInFrames,
        transition.alignment,
      )
      incomingTransition = transition
      incomingPortion = portions.rightPortion
    }
  }

  if (incomingTransition && outgoingTransition) {
    const adjusted = solveClipTransitionPressure(
      clip.durationInFrames,
      incomingPortion,
      outgoingPortion,
    )
    incomingPortion = adjusted.incomingPortion
    outgoingPortion = adjusted.outgoingPortion
  }

  if (incomingTransition && incomingPortion > 0) {
    blockedRanges.push({
      start: 0,
      end: Math.min(incomingPortion, clip.durationInFrames),
      transition: incomingTransition,
      role: 'incoming',
    })
  }

  if (outgoingTransition && outgoingPortion > 0) {
    blockedRanges.push({
      start: Math.max(0, clip.durationInFrames - outgoingPortion),
      end: clip.durationInFrames,
      transition: outgoingTransition,
      role: 'outgoing',
    })
  }

  return blockedRanges
}

export function isFrameInTransitionRegion(
  frame: number,
  clipId: string,
  clip: Pick<TimelineItem, 'durationInFrames'>,
  transitions: Transition[],
): BlockedFrameRange | undefined {
  const blockedRanges = getTransitionBlockedRanges(clipId, clip, transitions)

  for (const range of blockedRanges) {
    if (frame >= range.start && frame < range.end) {
      return range
    }
  }

  return undefined
}

export function getTransitionBlockedMessage(range: BlockedFrameRange): string {
  const position = range.role === 'outgoing' ? 'end' : 'start'
  return `Keyframes cannot be added here. This region is part of a transition at the ${position} of the clip.`
}
