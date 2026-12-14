import { useState, useCallback, useRef, useEffect, useEffectEvent } from 'react'
import type { TimelineItem } from '@/types/timeline'
import { useEditorStore } from '@/shared/state/editor'
import { commitPreviewFrameToCurrentFrame } from '@/shared/state/playback'
import type { SnapTarget } from '../types/drag'
import { useItemsStore } from '../stores/items-store'
import { useCompositionNavigationStore } from '../stores/composition-navigation-store'
import { useCompositionsStore } from '../stores/compositions-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { rateStretchItem } from '../stores/actions'
import { resolveSingleVideoMotionDelegate } from '../stores/actions/edit/motion-speed-sync'
import { useSelectionStore } from '@/shared/state/selection'
import { pixelsToTimeNow } from '@/features/timeline/utils/zoom-conversions'
import { useSnapCalculator } from './use-snap-calculator'
import { setActiveSnapTargetIfChanged } from '../utils/snap-target-state'
import { findNearestSnapTarget } from '../utils/timeline-snap-utils'
import {
  MIN_SPEED,
  MAX_SPEED,
  calculateSpeed,
  clampSpeed,
  sourceToTimelineFrames,
  timelineToSourceFrames,
} from '../utils/source-calculations'
import { useLinkedEditPreviewStore } from '../stores/linked-edit-preview-store'
import {
  expandItemIdsWithAttachedCaptions,
  getSynchronizedLinkedItems,
  getLinkedItemIds,
} from '../utils/linked-items'
import { applyRateStretchPreview, applyMovePreview } from '../utils/item-edit-preview'
import type { PreviewItemUpdate } from '../utils/item-edit-preview'
import { useTransitionsStore } from '../stores/transitions-store'
import { createRafCoalescedCallback } from '../utils/raf-coalesced-callback'
import { beginEditPreviewDrag } from '../stores/edit-preview-drag'

type StretchHandle = 'start' | 'end'

const LOOPING_MEDIA_MAX_DURATION = 30 * 60 * 10

export function isRateStretchableItem(item: Pick<TimelineItem, 'type' | 'label'>): boolean {
  const isGifImage = item.type === 'image' && item.label?.toLowerCase().endsWith('.gif')
  return item.type === 'video' || item.type === 'audio' || item.type === 'composition' || isGifImage
}

function getLoopingMediaStretchPreviewSpeed(
  initialSpeed: number,
  deltaFrames: number,
): number {
  const speedDelta = -(deltaFrames / 30) * 0.1
  return Math.round(Math.max(MIN_SPEED, Math.min(MAX_SPEED, initialSpeed + speedDelta)) * 100) / 100
}

function computeRipplePreviewUpdates(
  items: TimelineItem[],
  synchronizedIds: Set<string>,
  oldFrom: number,
  oldEnd: number,
  previewFrom: number,
  previewEnd: number,
): PreviewItemUpdate[] {
  const fromDelta = previewFrom - oldFrom
  const endDelta = previewEnd - oldEnd
  if (fromDelta === 0 && endDelta === 0) return []

  const transitions = useTransitionsStore.getState().transitions
  const movedIds = new Set<string>()
  const updates: PreviewItemUpdate[] = []

  const touchedTrackIds = new Set<string>()
  for (const i of items) {
    if (synchronizedIds.has(i.id)) touchedTrackIds.add(i.trackId)
  }

  const addMove = (itemId: string, delta: number) => {
    if (movedIds.has(itemId)) return
    const it = items.find((i) => i.id === itemId)
    if (!it) return
    movedIds.add(itemId)
    updates.push(applyMovePreview(it, delta))

    for (const linkedId of expandItemIdsWithAttachedCaptions(
      items,
      getLinkedItemIds(items, itemId),
    )) {
      if (linkedId === itemId || movedIds.has(linkedId)) continue
      const linked = items.find((i) => i.id === linkedId)
      if (linked) {
        movedIds.add(linkedId)
        updates.push(applyMovePreview(linked, delta))
      }
    }
  }

  if (endDelta !== 0) {
    for (const trackId of touchedTrackIds) {
      for (const i of items) {
        if (i.trackId === trackId && !synchronizedIds.has(i.id) && i.from >= oldEnd) {
          addMove(i.id, endDelta)
        }
      }
    }
    for (const t of transitions) {
      if (synchronizedIds.has(t.leftClipId) && !synchronizedIds.has(t.rightClipId)) {
        addMove(t.rightClipId, endDelta)
      }
    }
  }

  if (fromDelta !== 0) {
    for (const trackId of touchedTrackIds) {
      for (const i of items) {
        if (i.trackId === trackId && !synchronizedIds.has(i.id)) {
          const iEnd = i.from + i.durationInFrames
          if (iEnd <= oldFrom) addMove(i.id, fromDelta)
        }
      }
    }
    for (const t of transitions) {
      if (synchronizedIds.has(t.rightClipId) && !synchronizedIds.has(t.leftClipId)) {
        addMove(t.leftClipId, fromDelta)
      }
    }
  }

  return updates
}

interface StretchState {
  isStretching: boolean
  handle: StretchHandle | null
  startX: number
  initialFrom: number
  initialDuration: number
  sourceDuration: number
  sourceFps: number
  initialSpeed: number
  currentDelta: number
  isLoopingMedia: boolean
  isConstrained: boolean
  constraintLabel: string | null
}

function getExactTimelineDurationForSource(
  sourceDuration: number,
  speed: number,
  sourceFps: number,
  timelineFps: number,
): number {
  if (speed <= 0 || sourceFps <= 0 || timelineFps <= 0) return 1
  const sourceSeconds = sourceDuration / sourceFps
  return (sourceSeconds * timelineFps) / speed
}

export function getDurationLimits(
  sourceDuration: number,
  isLoopingMedia: boolean,
  sourceFps: number,
  timelineFps: number,
): { min: number; max: number } {
  if (isLoopingMedia) {
    return {
      min: Math.max(1, Math.ceil(sourceDuration / MAX_SPEED)),
      max: LOOPING_MEDIA_MAX_DURATION,
    }
  }
  const minDuration = Math.max(
    1,
    Math.ceil(getExactTimelineDurationForSource(sourceDuration, MAX_SPEED, sourceFps, timelineFps)),
  )
  const maxDuration = Math.max(
    minDuration,
    sourceToTimelineFrames(sourceDuration, MIN_SPEED, sourceFps, timelineFps),
  )
  return {
    min: minDuration,
    max: maxDuration,
  }
}

function getClampedSpeed(
  sourceDuration: number,
  timelineDuration: number,
  sourceFps: number,
  timelineFps: number,
): number {
  return clampSpeed(calculateSpeed(sourceDuration, timelineDuration, sourceFps, timelineFps))
}

export function resolveDurationAndSpeed(
  sourceDuration: number,
  proposedDuration: number,
  sourceFps: number,
  timelineFps: number,
): { duration: number; speed: number } {
  let duration = Math.max(1, Math.round(proposedDuration))
  let speed = getClampedSpeed(sourceDuration, duration, sourceFps, timelineFps)

  for (let i = 0; i < 5; i++) {
    const sourceFramesNeeded = timelineToSourceFrames(duration, speed, timelineFps, sourceFps)
    if (sourceFramesNeeded > sourceDuration) {
      const boundedDuration = Math.max(
        1,
        sourceToTimelineFrames(sourceDuration, speed, sourceFps, timelineFps),
      )
      if (boundedDuration === duration) break
      duration = boundedDuration
      speed = getClampedSpeed(sourceDuration, duration, sourceFps, timelineFps)
      continue
    }

    if (sourceFramesNeeded < sourceDuration && Math.abs(speed - MAX_SPEED) < 1e-6) {
      const minDurationAtCurrentSpeed = Math.max(
        1,
        Math.ceil(getExactTimelineDurationForSource(sourceDuration, speed, sourceFps, timelineFps)),
      )
      if (minDurationAtCurrentSpeed === duration) break
      duration = minDurationAtCurrentSpeed
      speed = getClampedSpeed(sourceDuration, duration, sourceFps, timelineFps)
      continue
    }

    break
  }

  return { duration, speed }
}

export function useRateStretch(
  item: TimelineItem,
  timelineDuration: number,
  trackLocked: boolean = false,
) {
  const pixelsToTime = pixelsToTimeNow
  const fps = useTimelineSettingsStore((s) => s.fps)
  const setDragState = useSelectionStore((s) => s.setDragState)
  const setActiveSnapTarget = useSelectionStore((s) => s.setActiveSnapTarget)

  const getItemFromStore = useCallback(() => {
    return useItemsStore.getState().items.find((i) => i.id === item.id) ?? item
  }, [item])

  const { getMagneticSnapTargets, getSnapThresholdFrames, isSnapEnabled } = useSnapCalculator(
    timelineDuration,
    item.id,
  )

  const [stretchState, setStretchState] = useState<StretchState>({
    isStretching: false,
    handle: null,
    startX: 0,
    initialFrom: 0,
    initialDuration: 0,
    sourceDuration: 0,
    sourceFps: 30,
    initialSpeed: 1,
    currentDelta: 0,
    isLoopingMedia: false,
    isConstrained: false,
    constraintLabel: null,
  })

  const stretchStateRef = useRef(stretchState)
  stretchStateRef.current = stretchState

  const prevSnapTargetRef = useRef<{ frame: number; type: string } | null>(null)
  const magneticSnapTargetsRef = useRef<SnapTarget[]>([])

  const findSnapForFrame = useCallback(
    (targetFrame: number): { snappedFrame: number; snapTarget: SnapTarget | null } => {
      const magneticSnapTargets = magneticSnapTargetsRef.current
      if (!isSnapEnabled() || magneticSnapTargets.length === 0) {
        return { snappedFrame: targetFrame, snapTarget: null }
      }

      const nearestTarget = findNearestSnapTarget(
        targetFrame,
        magneticSnapTargets,
        getSnapThresholdFrames(),
      )

      if (nearestTarget) {
        return { snappedFrame: nearestTarget.frame, snapTarget: nearestTarget }
      }

      return { snappedFrame: targetFrame, snapTarget: null }
    },
    [getSnapThresholdFrames, isSnapEnabled],
  )

  const onMouseMove = useEffectEvent((e: MouseEvent) => {
    if (!stretchStateRef.current.isStretching || trackLocked) return

    const deltaX = e.clientX - stretchStateRef.current.startX
    const deltaTime = pixelsToTime(deltaX)
    let deltaFrames = Math.round(deltaTime * fps)

    const {
      handle,
      initialFrom,
      initialDuration,
      sourceDuration,
      sourceFps,
      initialSpeed,
      isLoopingMedia,
    } = stretchStateRef.current

    if (isLoopingMedia) {
      const speedDelta = -(deltaFrames / 30) * 0.1
      const unconstrainedSpeed = initialSpeed + speedDelta
      const previewSpeed = getLoopingMediaStretchPreviewSpeed(initialSpeed, deltaFrames)
      const isConstrained = Math.abs(previewSpeed - unconstrainedSpeed) > 0.0001
      if (
        deltaFrames !== stretchStateRef.current.currentDelta ||
        isConstrained !== stretchStateRef.current.isConstrained
      ) {
        setStretchState((prev) => ({
          ...prev,
          currentDelta: deltaFrames,
          isConstrained,
          constraintLabel: isConstrained ? 'speed limit' : null,
        }))
      }
      const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
      const linkedPreviewUpdates = linkedSelectionEnabled
        ? getSynchronizedLinkedItems(useItemsStore.getState().items, item.id)
            .filter((linkedItem) => linkedItem.id !== item.id)
            .map((linkedItem) =>
              applyRateStretchPreview(linkedItem, initialFrom, initialDuration, previewSpeed, fps),
            )
        : []
      useLinkedEditPreviewStore.getState().setUpdates(linkedPreviewUpdates)
      return
    }

    const limits = getDurationLimits(sourceDuration, isLoopingMedia, sourceFps, fps)

    let targetEdgeFrame: number
    if (handle === 'start') {
      targetEdgeFrame = initialFrom + deltaFrames
    } else {
      targetEdgeFrame = initialFrom + initialDuration + deltaFrames
    }

    const { snappedFrame, snapTarget } = findSnapForFrame(targetEdgeFrame)

    if (snapTarget) {
      if (handle === 'start') {
        const newDelta = snappedFrame - initialFrom
        const proposedDuration = initialDuration - newDelta
        if (proposedDuration >= limits.min && proposedDuration <= limits.max) {
          deltaFrames = newDelta
        }
      } else {
        const newDelta = snappedFrame - (initialFrom + initialDuration)
        const proposedDuration = initialDuration + newDelta
        if (proposedDuration >= limits.min && proposedDuration <= limits.max) {
          deltaFrames = newDelta
        }
      }
    }

    const proposedDuration =
      handle === 'start' ? initialDuration - deltaFrames : initialDuration + deltaFrames
    const isConstrained = proposedDuration < limits.min || proposedDuration > limits.max

    if (
      deltaFrames !== stretchStateRef.current.currentDelta ||
      isConstrained !== stretchStateRef.current.isConstrained
    ) {
      setStretchState((prev) => ({
        ...prev,
        currentDelta: deltaFrames,
        isConstrained,
        constraintLabel: isConstrained ? 'speed limit' : null,
      }))
    }

    let previewDuration = Math.round(
      Math.max(
        limits.min,
        Math.min(
          limits.max,
          handle === 'start' ? initialDuration - deltaFrames : initialDuration + deltaFrames,
        ),
      ),
    )
    let previewFrom =
      handle === 'start'
        ? Math.round(initialFrom + (initialDuration - previewDuration))
        : Math.round(initialFrom)
    const resolvedPreview = resolveDurationAndSpeed(sourceDuration, previewDuration, sourceFps, fps)
    previewDuration = resolvedPreview.duration
    const previewSpeed = resolvedPreview.speed
    if (handle === 'start') {
      previewFrom = Math.round(initialFrom + (initialDuration - previewDuration))
    }

    const allItems = useItemsStore.getState().items
    const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
    const synchronizedItems = linkedSelectionEnabled
      ? getSynchronizedLinkedItems(allItems, item.id)
      : [item]
    const synchronizedIds = new Set(synchronizedItems.map((si) => si.id))

    const stretchedItemPreview: PreviewItemUpdate = {
      id: item.id,
      from: previewFrom,
      durationInFrames: previewDuration,
      speed: previewSpeed,
    }

    const linkedPreviewUpdates = linkedSelectionEnabled
      ? synchronizedItems
          .filter((linkedItem) => linkedItem.id !== item.id)
          .map((linkedItem) =>
            applyRateStretchPreview(
              linkedItem,
              linkedItem.from + (previewFrom - initialFrom),
              previewDuration,
              previewSpeed,
              fps,
            ),
          )
      : []

    const oldEnd = initialFrom + initialDuration
    const previewEnd = previewFrom + previewDuration
    const rippleUpdates = computeRipplePreviewUpdates(
      allItems,
      synchronizedIds,
      initialFrom,
      oldEnd,
      previewFrom,
      previewEnd,
    )

    useLinkedEditPreviewStore
      .getState()
      .setUpdates([stretchedItemPreview, ...linkedPreviewUpdates, ...rippleUpdates])

    setActiveSnapTargetIfChanged({
      previousRef: prevSnapTargetRef,
      snapTarget,
      setActiveSnapTarget,
    })
  })

  const onMouseUp = useEffectEvent(() => {
    if (stretchStateRef.current.isStretching) {
      const {
        handle,
        initialFrom,
        initialDuration,
        sourceDuration,
        sourceFps,
        initialSpeed,
        currentDelta,
        isLoopingMedia,
      } = stretchStateRef.current

      let newDuration: number
      let newFrom: number
      let newSpeed: number

      if (isLoopingMedia) {
        newDuration = initialDuration
        newFrom = initialFrom

        newSpeed = getLoopingMediaStretchPreviewSpeed(initialSpeed, currentDelta)

        if (Math.abs(newSpeed - initialSpeed) > 0.01) {
          rateStretchItem(item.id, newFrom, newDuration, newSpeed)
        }
      } else {
        const limits = getDurationLimits(sourceDuration, isLoopingMedia, sourceFps, fps)

        if (handle === 'start') {
          newDuration = Math.round(
            Math.max(limits.min, Math.min(limits.max, initialDuration - currentDelta)),
          )
          const durationChange = initialDuration - newDuration
          newFrom = Math.round(initialFrom + durationChange)
        } else {
          newDuration = Math.round(
            Math.max(limits.min, Math.min(limits.max, initialDuration + currentDelta)),
          )
          newFrom = Math.round(initialFrom)
        }

        const resolved = resolveDurationAndSpeed(sourceDuration, newDuration, sourceFps, fps)
        newDuration = resolved.duration
        newSpeed = resolved.speed
        if (handle === 'start') {
          const adjustedDurationChange = initialDuration - newDuration
          newFrom = Math.round(initialFrom + adjustedDurationChange)
        }

        if (newDuration !== initialDuration) {
          rateStretchItem(item.id, newFrom, newDuration, newSpeed, { keepSpeedCurve: true })
        }
      }

      setActiveSnapTarget(null)
      setDragState(null)
      useLinkedEditPreviewStore.getState().clear()
      prevSnapTargetRef.current = null
      magneticSnapTargetsRef.current = []

      setStretchState({
        isStretching: false,
        handle: null,
        startX: 0,
        initialFrom: 0,
        initialDuration: 0,
        sourceDuration: 0,
        sourceFps: 30,
        initialSpeed: 1,
        currentDelta: 0,
        isLoopingMedia: false,
        isConstrained: false,
        constraintLabel: null,
      })
    }
  })

  useEffect(() => {
    if (stretchState.isStretching) {
      const coalescedMouseMove = createRafCoalescedCallback(onMouseMove)
      const queueMouseMove = (event: MouseEvent) => coalescedMouseMove.queue(event)
      const handleCoalescedMouseUp = () => {
        coalescedMouseMove.flush()
        onMouseUp()
      }

      window.addEventListener('mousemove', queueMouseMove)
      window.addEventListener('mouseup', handleCoalescedMouseUp)

      return () => {
        coalescedMouseMove.cancel()
        window.removeEventListener('mousemove', queueMouseMove)
        window.removeEventListener('mouseup', handleCoalescedMouseUp)
        useLinkedEditPreviewStore.getState().clear()
        magneticSnapTargetsRef.current = []
      }
    }
  }, [stretchState.isStretching])

  const handleStretchStart = useCallback(
    (e: React.MouseEvent, handle: StretchHandle) => {
      if (e.button !== 0) return
      if (trackLocked) return

      const currentItem = getItemFromStore()

      if (!isRateStretchableItem(currentItem)) return

      e.stopPropagation()
      e.preventDefault()
      commitPreviewFrameToCurrentFrame()
      // Takes over the shared previews from a trim whose session result has not landed yet.
      beginEditPreviewDrag()

      setDragState({
        isDragging: true,
        draggedItemIds: [item.id],
        offset: { x: 0, y: 0 },
      })
      setActiveSnapTarget(null)

      const delegate = resolveSingleVideoMotionDelegate(
        currentItem,
        useCompositionsStore.getState().compositionById,
        useKeyframesStore.getState().keyframesByItemId,
        {
          activeCompositionId: useCompositionNavigationStore.getState().activeCompositionId,
          timelineFps: fps,
          items: useItemsStore.getState().items,
        },
      )
      const currentSpeed = delegate ? delegate.videoItem.speed || 1 : currentItem.speed || 1
      const isLoopingMedia = currentItem.type === 'image'
      magneticSnapTargetsRef.current = isLoopingMedia ? [] : getMagneticSnapTargets()

      let sourceDuration: number
      const sourceFps = currentItem.sourceFps ?? fps
      const sourceStart = currentItem.sourceStart ?? 0
      if (delegate) {
        sourceDuration = timelineToSourceFrames(
          currentItem.durationInFrames,
          currentSpeed,
          fps,
          sourceFps,
        )
      } else if (currentItem.sourceEnd !== undefined) {
        sourceDuration = Math.max(1, currentItem.sourceEnd - sourceStart)
      } else if (currentItem.sourceDuration) {
        sourceDuration = currentItem.sourceDuration - sourceStart
      } else {
        sourceDuration = timelineToSourceFrames(
          currentItem.durationInFrames,
          currentSpeed,
          fps,
          sourceFps,
        )
      }

      setStretchState({
        isStretching: true,
        handle,
        startX: e.clientX,
        initialFrom: currentItem.from,
        initialDuration: currentItem.durationInFrames,
        sourceDuration,
        sourceFps,
        initialSpeed: currentSpeed,
        currentDelta: 0,
        isLoopingMedia,
        isConstrained: false,
        constraintLabel: null,
      })
    },
    [
      trackLocked,
      getItemFromStore,
      item.id,
      fps,
      setActiveSnapTarget,
      setDragState,
      getMagneticSnapTargets,
    ],
  )

  const getVisualFeedback = useCallback(() => {
    if (!stretchState.isStretching) return null

    const {
      handle,
      initialFrom,
      initialDuration,
      sourceDuration,
      sourceFps,
      initialSpeed,
      currentDelta,
      isLoopingMedia,
    } = stretchState

    if (isLoopingMedia) {
      const previewSpeed = getLoopingMediaStretchPreviewSpeed(initialSpeed, currentDelta)

      return {
        from: initialFrom,
        duration: initialDuration,
        speed: previewSpeed,
      }
    }

    const limits = getDurationLimits(sourceDuration, isLoopingMedia, sourceFps, fps)

    let newDuration: number
    let newFrom: number

    if (handle === 'start') {
      newDuration = Math.round(
        Math.max(limits.min, Math.min(limits.max, initialDuration - currentDelta)),
      )
      const durationChange = initialDuration - newDuration
      newFrom = Math.round(initialFrom + durationChange)
    } else {
      newDuration = Math.round(
        Math.max(limits.min, Math.min(limits.max, initialDuration + currentDelta)),
      )
      newFrom = Math.round(initialFrom)
    }

    const resolved = resolveDurationAndSpeed(sourceDuration, newDuration, sourceFps, fps)
    newDuration = resolved.duration
    const previewSpeed = resolved.speed
    if (handle === 'start') {
      const adjustedDurationChange = initialDuration - newDuration
      newFrom = Math.round(initialFrom + adjustedDurationChange)
    }

    return {
      from: newFrom,
      duration: newDuration,
      speed: previewSpeed,
    }
  }, [stretchState, fps])

  return {
    isStretching: stretchState.isStretching,
    stretchHandle: stretchState.handle,
    stretchDelta: stretchState.currentDelta,
    stretchConstrained: stretchState.isConstrained,
    stretchConstraintLabel: stretchState.constraintLabel,
    handleStretchStart,
    getVisualFeedback,
  }
}
