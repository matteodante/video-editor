import { useCallback } from 'react'
import type { SnapTarget } from '../types/drag'
import { useItemsStore } from '../stores/items-store'
import { useMarkersStore } from '../stores/markers-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { useTransitionsStore } from '../stores/transitions-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import {
  generateGridSnapPoints,
  findNearestSnapTarget,
  calculateAdaptiveSnapThreshold,
  getFilteredItemSnapEdges,
} from '../utils/timeline-snap-utils'
import { getVisibleTrackIds } from '../utils/group-utils'
import { BASE_SNAP_THRESHOLD_PIXELS } from '../constants'
import { getZoomLevelNow, getPixelsPerSecondNow, pixelsToFrameNow } from '../utils/zoom-conversions'

type SnapExclusion = string | string[] | null

function normalizeExcludeIds(excludeItemIds: SnapExclusion): string[] {
  if (!excludeItemIds) return []
  return Array.isArray(excludeItemIds) ? excludeItemIds : [excludeItemIds]
}

function getMarkerSnapTargets(): SnapTarget[] {
  return useMarkersStore.getState().markers.map(({ frame }) => ({ frame, type: 'marker' }))
}

function getCurrentSnapThresholdFrames(): number {
  return calculateAdaptiveSnapThreshold(
    getZoomLevelNow(),
    BASE_SNAP_THRESHOLD_PIXELS,
    getPixelsPerSecondNow(),
    useTimelineSettingsStore.getState().fps,
  )
}

/**
 * Where media dropped at the pointer starts: on the nearest clip edge, marker, playhead or the
 * first frame. Null outside a timeline. While dragging, the guide at that place lights up.
 */
export function dropFrameAtPointer(
  { clientX, type }: { clientX: number; type: string },
  over: HTMLElement | null,
): number | null {
  const timeline = over?.closest('.timeline-container')
  if (!timeline) return null
  const left = timeline.getBoundingClientRect().left - timeline.scrollLeft
  const frame = pixelsToFrameNow(clientX - left)
  const dragging = type === 'dragover'
  if (!useTimelineSettingsStore.getState().snapEnabled) {
    if (dragging) useSelectionStore.getState().setActiveSnapTarget(null)
    return frame
  }
  const { items, tracks } = useItemsStore.getState()
  const targets: SnapTarget[] = [
    { frame: 0, type: 'grid' },
    { frame: usePlaybackStore.getState().currentFrame, type: 'playhead' },
    ...getMarkerSnapTargets(),
    ...getFilteredItemSnapEdges(
      items,
      useTransitionsStore.getState().transitions,
      getVisibleTrackIds(tracks),
    ),
  ]
  const target = findNearestSnapTarget(frame, targets, getCurrentSnapThresholdFrames())
  if (dragging) useSelectionStore.getState().setActiveSnapTarget(target)
  return target?.frame ?? frame
}

export function useSnapCalculator(
  timelineDuration: number,
  excludeItemIds: SnapExclusion,
  options: {
    includeTransitionMidpoints?: boolean
  } = {},
) {
  const includeTransitionMidpoints = options.includeTransitionMidpoints ?? true

  const getSnapThresholdFrames = useCallback(() => getCurrentSnapThresholdFrames(), [])

  const isSnapEnabled = useCallback(() => {
    return useTimelineSettingsStore.getState().snapEnabled
  }, [])

  const getMagneticSnapTargets = useCallback(
    (excludeItemIdsOverride?: SnapExclusion) => {
      const { items, tracks } = useItemsStore.getState()
      const transitions = useTransitionsStore.getState().transitions
      const visibleTrackIds = getVisibleTrackIds(tracks)
      const resolvedExcludeIds =
        excludeItemIdsOverride === undefined ? excludeItemIds : excludeItemIdsOverride
      const excludeIds = normalizeExcludeIds(resolvedExcludeIds)
      const targets: SnapTarget[] = getFilteredItemSnapEdges(
        items,
        transitions,
        visibleTrackIds,
        excludeIds,
        {
          includeTransitionMidpoints,
        },
      )

      targets.push(...getMarkerSnapTargets())
      return targets
    },
    [excludeItemIds, includeTransitionMidpoints],
  )

  const generateSnapTargets = useCallback(() => {
    const { fps } = useTimelineSettingsStore.getState()
    const targets: SnapTarget[] = []
    const gridFrames = generateGridSnapPoints(timelineDuration, fps, getZoomLevelNow())

    for (const frame of gridFrames) {
      targets.push({ frame, type: 'grid' })
    }
    targets.push(...getMagneticSnapTargets())

    return targets
  }, [getMagneticSnapTargets, timelineDuration])

  const calculateSnap = useCallback(
    (targetStartFrame: number, itemDurationInFrames: number) => {
      if (!isSnapEnabled()) {
        return {
          snappedFrame: targetStartFrame,
          snapTarget: null,
          didSnap: false,
        }
      }

      const targetEndFrame = targetStartFrame + itemDurationInFrames
      const snapThresholdFrames = getSnapThresholdFrames()

      const currentFrame = usePlaybackStore.getState().currentFrame
      const allTargets: SnapTarget[] = [
        ...generateSnapTargets(),
        { frame: currentFrame, type: 'playhead' as const },
      ]

      const nearestStartTarget = findNearestSnapTarget(
        targetStartFrame,
        allTargets,
        snapThresholdFrames,
      )

      const nearestEndTarget = findNearestSnapTarget(
        targetEndFrame,
        allTargets,
        snapThresholdFrames,
      )

      const startDistance = nearestStartTarget
        ? Math.abs(targetStartFrame - nearestStartTarget.frame)
        : Infinity
      const endDistance = nearestEndTarget
        ? Math.abs(targetEndFrame - nearestEndTarget.frame)
        : Infinity

      if (startDistance < endDistance) {
        if (nearestStartTarget) {
          return {
            snappedFrame: nearestStartTarget.frame,
            snapTarget: nearestStartTarget,
            didSnap: true,
          }
        }
      } else if (endDistance < Infinity) {
        if (nearestEndTarget) {
          const adjustedStartFrame = nearestEndTarget.frame - itemDurationInFrames
          return {
            snappedFrame: adjustedStartFrame,
            snapTarget: nearestEndTarget,
            didSnap: true,
          }
        }
      }

      return {
        snappedFrame: targetStartFrame,
        snapTarget: null,
        didSnap: false,
      }
    },
    [generateSnapTargets, getSnapThresholdFrames, isSnapEnabled],
  )

  return {
    calculateSnap,
    getMagneticSnapTargets,
    getSnapThresholdFrames,
    isSnapEnabled,
  }
}
