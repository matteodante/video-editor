import type { TimelineItem } from '@/types/timeline'
import { toRate } from '@/studio/time'
import {
  clampTrimExtension,
  trimClipTiming,
  trimReversedVideoTiming,
  type ClipTimingUpdate,
} from '@/studio/speed'
import {
  getSourceProperties,
  getMaxTimelineDuration as calcMaxDuration,
  getMaxStartExtension,
  isMediaItem,
  timelineToSourceFrames,
} from './source-calculations'
import { useCompositionsStore } from '../stores/compositions-store'
import { isCompositionAudioItem } from '@/shared/utils/linked-media'

export type TrimHandle = 'start' | 'end'

interface TrimClampResult {
  clampedAmount: number
  maxExtend: number | null
}

function getEffectiveSourceDuration(item: TimelineItem): number | undefined {
  const compositionId =
    item.type === 'composition'
      ? item.compositionId
      : isCompositionAudioItem(item)
        ? item.compositionId
        : null
  if (compositionId) {
    const subComp = useCompositionsStore.getState().getComposition(compositionId)
    if (subComp) return subComp.durationInFrames
  }
  return getSourceProperties(item).sourceDuration
}

export function clampTrimAmount(
  item: TimelineItem,
  handle: TrimHandle,
  trimAmount: number,
  timelineFps: number = 30,
): TrimClampResult {
  let clampedAmount = trimAmount
  let maxExtend: number | null = null

  if (isMediaItem(item)) {
    const extension = clampMediaExtension(item, handle, trimAmount, timelineFps)
    if (extension !== null) {
      clampedAmount = extension.clampedAmount
      maxExtend = extension.maxExtend
    }
  }

  clampedAmount = clampToMinDuration(item.durationInFrames, handle, clampedAmount)

  return { clampedAmount, maxExtend }
}

function clampMediaExtension(
  item: TimelineItem,
  handle: TrimHandle,
  trimAmount: number,
  timelineFps: number,
): TrimClampResult | null {
  const exact = clampTrimExtension(
    { ...item, sourceDuration: getEffectiveSourceDuration(item) },
    handle,
    trimAmount,
    timelineFps,
  )
  if (exact !== null) return exact
  return handle === 'start'
    ? clampStartExtension(item, trimAmount, timelineFps)
    : clampEndExtension(item, trimAmount, timelineFps)
}

function clampStartExtension(
  item: TimelineItem,
  trimAmount: number,
  timelineFps: number,
): TrimClampResult | null {
  if (trimAmount >= 0) return null
  const { sourceStart, sourceEnd, sourceFps, speed } = getSourceProperties(item)
  const sourceDuration = getEffectiveSourceDuration(item)
  const effectiveSourceFps = sourceFps ?? timelineFps
  const maxExtend =
    item.isReversed === true && sourceDuration !== undefined
      ? getMaxStartExtension(
          sourceDuration - (sourceEnd ?? sourceDuration),
          speed,
          effectiveSourceFps,
          timelineFps,
        )
      : getMaxStartExtension(sourceStart, speed, effectiveSourceFps, timelineFps)
  return { clampedAmount: Math.max(-maxExtend, trimAmount), maxExtend }
}

function clampEndExtension(
  item: TimelineItem,
  trimAmount: number,
  timelineFps: number,
): TrimClampResult | null {
  if (trimAmount <= 0) return null
  const { sourceStart, sourceFps, speed } = getSourceProperties(item)
  const sourceDuration = getEffectiveSourceDuration(item)
  const effectiveSourceFps = sourceFps ?? timelineFps
  if (item.isReversed === true) {
    const maxDuration =
      item.durationInFrames +
      getMaxStartExtension(sourceStart, speed, effectiveSourceFps, timelineFps)
    const maxExtend = maxDuration - item.durationInFrames
    return { clampedAmount: Math.min(trimAmount, maxExtend), maxExtend }
  }
  if (sourceDuration === undefined) return null
  const maxDuration = calcMaxDuration(
    sourceDuration,
    sourceStart,
    speed,
    effectiveSourceFps,
    timelineFps,
  )
  const maxExtend = maxDuration - item.durationInFrames
  return { clampedAmount: Math.min(trimAmount, maxExtend), maxExtend }
}

export function clampToAdjacentItems(
  item: TimelineItem,
  handle: TrimHandle,
  trimAmount: number,
  allItems: TimelineItem[],
  transitionLinkedIds?: Set<string>,
): number {
  const itemEnd = item.from + item.durationInFrames

  if (handle === 'end' && trimAmount > 0) {
    let nearestStart = Infinity
    for (const other of allItems) {
      if (other.id === item.id) continue
      if (other.trackId !== item.trackId) continue
      if (transitionLinkedIds?.has(other.id)) continue
      if (other.from >= itemEnd) {
        nearestStart = Math.min(nearestStart, other.from)
      }
    }
    if (nearestStart !== Infinity) {
      const maxExtend = nearestStart - itemEnd
      if (trimAmount > maxExtend) {
        return maxExtend
      }
    }
  } else if (handle === 'start' && trimAmount < 0) {
    let nearestEnd = -Infinity
    for (const other of allItems) {
      if (other.id === item.id) continue
      if (other.trackId !== item.trackId) continue
      if (transitionLinkedIds?.has(other.id)) continue
      const otherEnd = other.from + other.durationInFrames
      if (otherEnd <= item.from) {
        nearestEnd = Math.max(nearestEnd, otherEnd)
      }
    }
    if (nearestEnd !== -Infinity) {
      const maxExtend = item.from - nearestEnd
      if (-trimAmount > maxExtend) {
        return maxExtend > 0 ? -maxExtend : 0
      }
    }
  }

  return trimAmount
}

function clampToMinDuration(
  currentDuration: number,
  handle: TrimHandle,
  trimAmount: number,
): number {
  if (handle === 'start') {
    const newDuration = currentDuration - trimAmount
    if (newDuration <= 0) {
      return currentDuration - 1
    }
  } else {
    const newDuration = currentDuration + trimAmount
    if (newDuration <= 0) {
      return -currentDuration + 1
    }
  }
  return trimAmount
}

type TrimSourceUpdate = ClipTimingUpdate

export function calculateTrimSourceUpdate(
  item: TimelineItem,
  handle: TrimHandle,
  clampedAmount: number,
  newDuration: number,
  timelineFps: number = 30,
): TrimSourceUpdate | null {
  if (!isMediaItem(item)) return null
  const exact = trimClipTiming(
    { ...item, sourceDuration: getEffectiveSourceDuration(item) },
    handle,
    clampedAmount,
    newDuration,
    timelineFps,
  )
  if (exact !== null) return exact

  const reversedExact = trimReversedVideoTiming(
    { ...item, sourceDuration: getEffectiveSourceDuration(item) },
    handle,
    clampedAmount,
    timelineFps,
  )
  if (reversedExact !== null) return reversedExact

  const { sourceStart, sourceEnd, sourceFps, speed } = getSourceProperties(item)
  const sourceDuration = getEffectiveSourceDuration(item)
  const effectiveSourceFps = sourceFps ?? timelineFps

  if (item.type === 'audio') {
    const projRate = toRate(timelineFps)
    const srcRate = toRate(effectiveSourceFps)
    const rateRatio = (srcRate.num * projRate.den) / Math.max(1, srcRate.den * projRate.num)
    const delta = clampedAmount * speed * rateRatio
    if (handle === 'start') {
      if (item.isReversed === true) {
        const currentSourceEnd =
          sourceEnd ?? sourceDuration ?? sourceStart + newDuration * speed * rateRatio
        const nextSourceEnd = currentSourceEnd - delta
        return {
          sourceEnd: Math.max(
            sourceStart + 1e-6,
            sourceDuration !== undefined ? Math.min(sourceDuration, nextSourceEnd) : nextSourceEnd,
          ),
        }
      }
      return { sourceStart: Math.max(0, sourceStart + delta) }
    }
    if (item.isReversed === true) {
      const currentSourceEnd =
        sourceEnd ?? sourceDuration ?? sourceStart + newDuration * speed * rateRatio
      return {
        sourceStart: Math.min(Math.max(0, currentSourceEnd - 1e-6), Math.max(0, sourceStart - delta)),
      }
    }
    const recomputedSourceEnd = sourceStart + newDuration * speed * rateRatio
    const nextSourceEnd = item.sourceEnd !== undefined ? item.sourceEnd + delta : recomputedSourceEnd
    const bounded = Math.max(sourceStart + 1e-6, nextSourceEnd)
    return {
      sourceEnd: sourceDuration !== undefined ? Math.min(bounded, sourceDuration) : bounded,
    }
  }

  if (handle === 'start') {
    const sourceFramesDelta = timelineToSourceFrames(
      clampedAmount,
      speed,
      timelineFps,
      effectiveSourceFps,
    )
    if (item.isReversed === true) {
      const currentSourceEnd = sourceEnd ?? sourceDuration ?? sourceStart + 1
      const nextSourceEnd = currentSourceEnd - sourceFramesDelta
      return {
        sourceEnd: Math.max(
          sourceStart + 1,
          sourceDuration !== undefined ? Math.min(sourceDuration, nextSourceEnd) : nextSourceEnd,
        ),
      }
    }
    return { sourceStart: sourceStart + sourceFramesDelta }
  } else {
    const sourceFramesDelta = timelineToSourceFrames(
      clampedAmount,
      speed,
      timelineFps,
      effectiveSourceFps,
    )
    if (item.isReversed === true) {
      const currentSourceEnd = sourceEnd ?? sourceDuration ?? sourceStart + 1
      return {
        sourceStart: Math.min(currentSourceEnd - 1, Math.max(0, sourceStart - sourceFramesDelta)),
      }
    }
    const explicitSourceEnd = item.sourceEnd
    const recomputedSourceEnd =
      sourceStart + timelineToSourceFrames(newDuration, speed, timelineFps, effectiveSourceFps)
    const newSourceEnd =
      explicitSourceEnd !== undefined ? explicitSourceEnd + sourceFramesDelta : recomputedSourceEnd

    const minSourceEnd = sourceStart + 1
    const boundedByMin = Math.max(minSourceEnd, newSourceEnd)
    const clampedSourceEnd =
      sourceDuration !== undefined ? Math.min(boundedByMin, sourceDuration) : boundedByMin
    return {
      sourceEnd: clampedSourceEnd,
    }
  }
}
