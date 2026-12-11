import type { TimelineTrack, TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import type { AudioEqSettings } from '@/types/audio'
import type { CompositionInputProps } from '@/types/export'
import type {
  ItemKeyframes,
  Keyframe,
  PropertyKeyframes,
  VectorKeyframe,
  VectorPropertyKeyframes,
} from '@/types/keyframe'
import {
  resolveKeyframedScalarValue,
  interpolateVectorPropertyValue,
} from '@/features/export/deps/keyframes'
import {
  resolveEffectiveTrackStates,
  timelineToSourceFrames,
} from '@/features/export/deps/timeline-frame'
import { appendVirtualTranscriptCaptionTrack } from '@/features/export/deps/caption-items'
import { createLogger } from '@/shared/logging/logger'
import { resolveReverseConformedVideoItem } from '@/shared/utils/reverse-conform-item'
import { windowClipTiming } from '@/studio/speed'

const log = createLogger('TimelineToComposition')

export function convertTimelineToComposition(
  tracks: TimelineTrack[],
  items: TimelineItem[],
  transitions: Transition[],
  fps: number,
  width: number,
  height: number,
  inPoint?: number | null,
  outPoint?: number | null,
  keyframes?: ItemKeyframes[],
  backgroundColor?: string,
  busAudioEq?: AudioEqSettings,
  masterBusDb?: number,
): CompositionInputProps {
  items = items.map((item) =>
    item.type === 'video' ? resolveReverseConformedVideoItem(item, fps, { mode: 'export' }) : item,
  )

  tracks = resolveEffectiveTrackStates(tracks)

  const hasInOutRange =
    inPoint !== null &&
    inPoint !== undefined &&
    outPoint !== null &&
    outPoint !== undefined &&
    outPoint > inPoint

  let processedItems = items
  let durationInFrames: number

  const itemKeyframeOffsets = new Map<string, number>()

  if (hasInOutRange) {
    processedItems = items
      .filter((item) => {
        const itemStart = item.from
        const itemEnd = item.from + item.durationInFrames
        return itemEnd > inPoint! && itemStart < outPoint!
      })
      .map((item) => {
        const itemStart = item.from
        const itemEnd = item.from + item.durationInFrames

        const newFrom = Math.max(0, itemStart - inPoint!)

        let newDuration = item.durationInFrames
        let additionalTrimStart = 0
        let additionalTrimEnd = 0

        if (itemStart < inPoint!) {
          additionalTrimStart = inPoint! - itemStart
          newDuration -= additionalTrimStart
        }

        if (itemEnd > outPoint!) {
          additionalTrimEnd = itemEnd - outPoint!
          newDuration -= additionalTrimEnd
        }

        if (additionalTrimStart > 0) {
          itemKeyframeOffsets.set(item.id, additionalTrimStart)
        }

        const adjustedItem = {
          ...item,
          from: newFrom,
          durationInFrames: newDuration,
        }

        if (item.type === 'video' || item.type === 'audio') {
          const currentTrimStart = item.trimStart || 0
          const currentTrimEnd = item.trimEnd || 0
          const currentSourceStart = item.sourceStart || 0
          const speed = item.speed || 1
          const sourceFps = item.sourceFps ?? fps

          const sourceTrimStart = timelineToSourceFrames(additionalTrimStart, speed, fps, sourceFps)
          const sourceTrimEnd = timelineToSourceFrames(additionalTrimEnd, speed, fps, sourceFps)

          const mediaItem = adjustedItem as typeof item
          mediaItem.trimStart = currentTrimStart + sourceTrimStart
          mediaItem.trimEnd = currentTrimEnd + sourceTrimEnd
          if (item.isReversed === true) {
            const currentSourceEnd =
              item.sourceEnd ??
              currentSourceStart +
                timelineToSourceFrames(item.durationInFrames, speed, fps, sourceFps)
            mediaItem.sourceStart = currentSourceStart + sourceTrimEnd
            mediaItem.sourceEnd = Math.max(
              mediaItem.sourceStart + 1,
              currentSourceEnd - sourceTrimStart,
            )
          } else {
            mediaItem.sourceStart = currentSourceStart + sourceTrimStart
            if (item.sourceEnd !== undefined && sourceTrimEnd > 0) {
              mediaItem.sourceEnd = Math.max(
                mediaItem.sourceStart + 1,
                item.sourceEnd - sourceTrimEnd,
              )
            }
          }
          mediaItem.offset = mediaItem.trimStart
          const exact = windowClipTiming(item, additionalTrimStart, newDuration, fps)
          if (exact !== null) {
            Object.assign(mediaItem, exact, {
              trimStart: currentTrimStart + (exact.sourceStart! - currentSourceStart),
              sourceEnd: item.sourceEnd === undefined ? undefined : exact.sourceEnd,
            })
            mediaItem.offset = mediaItem.trimStart
          }
        }

        if (item.type === 'composition' && additionalTrimStart > 0) {
          adjustedItem.sourceStart = (item.sourceStart || 0) + additionalTrimStart
        }

        if (item.type === 'subtitle' && (additionalTrimStart > 0 || additionalTrimEnd > 0)) {
          const trimStartSeconds = additionalTrimStart / fps
          const trimmedDurationSeconds = newDuration / fps
          const subtitleItem = adjustedItem as typeof item
          subtitleItem.cues = item.cues
            .map((cue) => ({
              ...cue,
              startSeconds: Math.max(0, cue.startSeconds - trimStartSeconds),
              endSeconds: Math.min(trimmedDurationSeconds, cue.endSeconds - trimStartSeconds),
            }))
            .filter((cue) => cue.text.trim().length > 0 && cue.endSeconds > cue.startSeconds)
        }

        return adjustedItem
      })

    durationInFrames = outPoint! - inPoint!
  } else {
    const maxEndFrame =
      items.length > 0
        ? Math.max(...items.map((item) => item.from + item.durationInFrames))
        : fps * 10

    durationInFrames = Math.max(maxEndFrame, fps)
  }

  const tracksWithItems: TimelineTrack[] = tracks.map((track) => ({
    ...track,
    items: processedItems.filter((item) => item.trackId === track.id),
  }))

  const sortedTracks = appendVirtualTranscriptCaptionTrack(
    tracksWithItems,
    fps,
    width,
    height,
  ).sort((a, b) => b.order - a.order)

  const processedItemIds = new Set(processedItems.map((item) => item.id))
  const processedTransitions = transitions.filter(
    (t) => processedItemIds.has(t.leftClipId) && processedItemIds.has(t.rightClipId),
  )

  const processedKeyframes = processKeyframesForExport(
    keyframes ?? [],
    processedItems,
    items,
    itemKeyframeOffsets,
    processedItemIds,
    fps,
  )

  log.debug('Keyframes processing', {
    inputKeyframes: keyframes?.length ?? 0,
    outputKeyframes: processedKeyframes.length,
    hasIOMarkerOffsets: itemKeyframeOffsets.size > 0,
    hasSplitClips: processedItems.some((item) => item.originId),
    keyframeDetails: processedKeyframes.map((kf) => ({
      itemId: kf.itemId,
      properties: kf.properties.map((p) => ({
        property: p.property,
        keyframeCount: p.keyframes.length,
        frames: p.keyframes.map((k) => k.frame),
        values: p.keyframes.map((k) => k.value),
      })),
    })),
  })

  return {
    fps,
    durationInFrames,
    width,
    height,
    tracks: sortedTracks,
    transitions: processedTransitions,
    keyframes: processedKeyframes,
    backgroundColor,
    busAudioEq,
    masterBusDb,
  }
}

function processKeyframesForExport(
  keyframes: ItemKeyframes[],
  processedItems: TimelineItem[],
  originalItems: TimelineItem[],
  ioMarkerOffsets: Map<string, number>,
  processedItemIds: Set<string>,
  fps: number,
): ItemKeyframes[] {
  const hasIOMarkerOffsets = ioMarkerOffsets.size > 0
  const hasSplitClips = processedItems.some((item) => item.originId)

  if (!hasIOMarkerOffsets && !hasSplitClips) {
    return keyframes.filter((kf) => processedItemIds.has(kf.itemId))
  }

  const keyframesByItemId = new Map<string, ItemKeyframes>()

  for (const kf of keyframes) {
    keyframesByItemId.set(kf.itemId, kf)
  }

  const result: ItemKeyframes[] = []

  for (const item of processedItems) {
    let itemKeyframes = keyframesByItemId.get(item.id)
    let splitFrameOffset = 0

    const originalItem = originalItems.find((i) => i.id === item.id)

    let isInherited = false
    if (!itemKeyframes && item.originId) {
      const parentKeyframes = keyframesByItemId.get(item.originId)
      if (parentKeyframes) {
        itemKeyframes = parentKeyframes
        isInherited = true

        if (originalItem) {
          splitFrameOffset = calculateSplitKeyframeOffset(originalItem, originalItems)
        }
      }
    }

    if (!itemKeyframes) continue

    if (isInherited) {
      const filteredProperties = itemKeyframes.properties.filter((p) => p.property !== 'opacity')
      if (
        filteredProperties.length === 0 &&
        !itemKeyframes.vectorProperties?.some((property) => property.keyframes.length > 0)
      ) {
        continue
      }
      itemKeyframes = { ...itemKeyframes, properties: filteredProperties }
    }

    const ioMarkerOffset = ioMarkerOffsets.get(item.id) ?? 0

    const totalOffset = splitFrameOffset + ioMarkerOffset

    if (totalOffset > 0) {
      const adjustedKeyframes = adjustKeyframesForIOMarkers(
        { ...itemKeyframes, itemId: item.id },
        totalOffset,
        fps,
      )

      if (
        adjustedKeyframes.properties.some((p: PropertyKeyframes) => p.keyframes.length > 0) ||
        adjustedKeyframes.vectorProperties?.some((property) => property.keyframes.length > 0)
      ) {
        result.push(adjustedKeyframes)
      }
    } else {
      if (itemKeyframes.itemId !== item.id) {
        result.push({ ...itemKeyframes, itemId: item.id })
      } else {
        result.push(itemKeyframes)
      }
    }
  }

  return result
}

function calculateSplitKeyframeOffset(item: TimelineItem, originalItems: TimelineItem[]): number {
  if (!item.originId) {
    return 0
  }

  if (item.type !== 'video' && item.type !== 'audio') {
    return 0
  }

  const currentSourceStart = item.sourceStart ?? 0
  const speed = item.speed ?? 1

  const siblingItems = originalItems.filter(
    (i) => i.originId === item.originId || i.id === item.originId,
  )

  if (siblingItems.length === 0) {
    return 0
  }

  const mediaItems = siblingItems.filter((i) => i.type === 'video' || i.type === 'audio')
  if (mediaItems.length === 0) {
    return 0
  }

  const originalSourceStart = Math.min(...mediaItems.map((i) => i.sourceStart ?? 0))

  const sourceFrameDiff = currentSourceStart - originalSourceStart
  const timelineFrameOffset = Math.round(sourceFrameDiff / speed)

  return timelineFrameOffset
}

function adjustKeyframesForIOMarkers(
  itemKeyframes: ItemKeyframes,
  frameOffset: number,
  fps: number,
): ItemKeyframes {
  if (frameOffset === 0) {
    return itemKeyframes
  }

  const adjustedProperties: PropertyKeyframes[] = itemKeyframes.properties.map((propKf) => {
    const originalKeyframes = propKf.keyframes

    if (originalKeyframes.length === 0) {
      return propKf
    }

    const offsetKeyframes: Keyframe[] = originalKeyframes.map((kf) => ({
      ...kf,
      frame: kf.frame - frameOffset,
    }))

    const keyframesBeforeZero = offsetKeyframes.filter((kf) => kf.frame < 0)
    const keyframesAtOrAfterZero = offsetKeyframes.filter((kf) => kf.frame >= 0)

    if (keyframesAtOrAfterZero.length === 0 && keyframesBeforeZero.length > 0) {
      const lastKeyframe = keyframesBeforeZero[keyframesBeforeZero.length - 1]!
      return {
        ...propKf,
        keyframes: [
          {
            ...lastKeyframe,
            frame: 0,
          },
        ],
      }
    }

    if (keyframesBeforeZero.length > 0 && keyframesAtOrAfterZero.length > 0) {
      const hasKeyframeAtZero = keyframesAtOrAfterZero.some((kf) => kf.frame === 0)

      if (!hasKeyframeAtZero) {
        const valueAtZero = resolveKeyframedScalarValue(
          originalKeyframes,
          frameOffset,
          originalKeyframes[0]!.value,
        )

        const lastBeforeZero = keyframesBeforeZero[keyframesBeforeZero.length - 1]!

        const keyframeAtZero: Keyframe = {
          id: `${lastBeforeZero.id}-interpolated-0`,
          frame: 0,
          value: valueAtZero,
          easing: lastBeforeZero.easing,
          easingConfig: lastBeforeZero.easingConfig,
        }

        return {
          ...propKf,
          keyframes: [keyframeAtZero, ...keyframesAtOrAfterZero],
        }
      }
    }

    return {
      ...propKf,
      keyframes: keyframesAtOrAfterZero,
    }
  })

  const adjustedVectorProperties: VectorPropertyKeyframes[] | undefined =
    itemKeyframes.vectorProperties?.map((property) => {
      const originalKeyframes = property.keyframes
      if (originalKeyframes.length === 0) return property

      const offsetKeyframes = originalKeyframes.map((keyframe) => ({
        ...keyframe,
        frame: keyframe.frame - frameOffset,
      }))
      const keyframesBeforeZero = offsetKeyframes.filter((keyframe) => keyframe.frame < 0)
      const keyframesAtOrAfterZero = offsetKeyframes.filter((keyframe) => keyframe.frame >= 0)

      if (keyframesAtOrAfterZero.length === 0 && keyframesBeforeZero.length > 0) {
        const lastKeyframe = keyframesBeforeZero[keyframesBeforeZero.length - 1]!
        return { ...property, keyframes: [{ ...lastKeyframe, frame: 0 }] }
      }

      if (
        keyframesBeforeZero.length > 0 &&
        keyframesAtOrAfterZero.length > 0 &&
        !keyframesAtOrAfterZero.some((keyframe) => keyframe.frame === 0)
      ) {
        const lastBeforeZero = keyframesBeforeZero[keyframesBeforeZero.length - 1]!
        const valueAtZero = interpolateVectorPropertyValue(
          property.property,
          originalKeyframes,
          frameOffset,
          originalKeyframes[0]!.value,
          fps,
        )
        const keyframeAtZero: VectorKeyframe = {
          ...lastBeforeZero,
          id: `${lastBeforeZero.id}-interpolated-0`,
          frame: 0,
          value: valueAtZero,
        }
        return { ...property, keyframes: [keyframeAtZero, ...keyframesAtOrAfterZero] }
      }

      return { ...property, keyframes: keyframesAtOrAfterZero }
    })

  return {
    ...itemKeyframes,
    properties: adjustedProperties,
    vectorProperties: adjustedVectorProperties,
  }
}
