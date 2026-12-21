import { useState, useCallback, useRef, useEffect } from 'react'
import { resolveEffectiveTrackStates } from '../utils/group-utils'
import type { TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { commitPreviewFrameToCurrentFrame } from '@/shared/state/playback'
import { useEditorStore } from '@/shared/state/editor'
import { toast } from 'sonner'
import type { SnapTarget } from '../types/drag'
import { useItemsStore } from '../stores/items-store'
import { useSelectionStore } from '@/shared/state/selection'
import { useDragInteractionPreamble } from './use-drag-interaction-preamble'
import { findNearestSnapTargetExcluding } from '../utils/timeline-snap-utils'
import { setActiveSnapTargetIfChanged } from '../utils/snap-target-state'
import { clampTrimAmount, clampToAdjacentItems, type TrimHandle } from '../utils/trim-utils'
import { useTransitionsStore } from '../stores/transitions-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useRollingEditPreviewStore } from '../stores/rolling-edit-preview-store'
import { useRippleEditPreviewStore } from '../stores/ripple-edit-preview-store'
import { useTransitionBreakPreviewStore } from '../stores/transition-break-preview-store'
import { useLinkedEditPreviewStore } from '../stores/linked-edit-preview-store'
import {
  rollingTrimItems,
  rippleTrimItem,
  trimItemEnd as trimSelectedItemEnds,
  trimItemBreakingTransition,
  trimItemStart as trimSelectedItemStarts,
} from '../stores/actions/item-actions'
import { beginEditPreviewDrag, clearEditPreviewsAfter } from '../stores/edit-preview-drag'
import { useSessionStore } from '../stores/session-store'
import { refuseSessionEdit } from '../stores/session-refusal'
import {
  buildInsertedGapPreviewUpdatesForSyncLockedTracks,
  buildRemovedIntervalPreviewUpdatesForSyncLockedTracks,
} from '../stores/actions/sync-lock-ripple'
import { findHandleNeighborWithTransitions } from '../utils/transition-linked-neighbors'
import {
  buildAttachedCaptionBoundsPreviewUpdates,
  buildSynchronizedLinkedMoveUpdates,
  expandSelectionWithLinkedItems,
  filterUnlockedItemIds,
  getSynchronizedLinkedCounterpartPair,
  getEditLockedTrackIds,
  getTrimPreviewItems,
} from '../utils/linked-items'
import {
  applyMovePreview,
  applyTrimEndPreview,
  applyTrimStartPreview,
  type PreviewItemUpdate,
} from '../utils/item-edit-preview'
import {
  clampRippleTrimDeltaToPreserveEditState,
  clampRollingTrimDeltaToPreserveEditState,
} from '../utils/trim-edit-constraints'
import { getTransitionBridgeAtHandle } from '../utils/transition-edit-guards'
import { createRafCoalescedCallback } from '../utils/raf-coalesced-callback'

interface TrimState {
  isTrimming: boolean
  handle: TrimHandle | null
  startX: number
  initialFrom: number
  initialDuration: number
  currentDelta: number
  isRollingEdit: boolean
  isRippleEdit: boolean
  neighborId: string | null
  forcedMode: 'rolling' | 'ripple' | null
  isConstrained: boolean
  constraintLabel: string | null
  destroyTransitionAtHandle: boolean
  trimmedItemIds: string[]
}

const TRIM_EDGE_ALIGNMENT_EPSILON = 1e-6

function areTrimEdgesAligned(left: number, right: number): boolean {
  return Math.abs(left - right) <= TRIM_EDGE_ALIGNMENT_EPSILON
}

interface TrimPointerDrag {
  handle: TrimHandle
  initialFrom: number
  initialDuration: number
  forcedMode: 'rolling' | 'ripple' | null
  trimmedItemIds: string[]
  destroyTransitionAtHandle: boolean
  altKey: boolean
  shiftKey: boolean
}

interface TrimEditModes {
  forcedMode: 'rolling' | 'ripple' | null
  isRollingEdit: boolean
  isRippleEdit: boolean
}

interface TrimClampResult {
  deltaFrames: number
  isConstrained: boolean
  constraintLabel: string | null
}

type SnapFrameResolver = (
  targetFrame: number,
  excludeItemIds?: Set<string>,
) => { snappedFrame: number; snapTarget: SnapTarget | null }

function resolveTrimEditModes(drag: TrimPointerDrag): TrimEditModes {
  const forcedMode = drag.forcedMode
  return {
    forcedMode,
    isRollingEdit:
      forcedMode === 'rolling' || (forcedMode === null && drag.altKey && !drag.shiftKey),
    isRippleEdit: forcedMode === 'ripple' || (forcedMode === null && drag.shiftKey),
  }
}

function resolveNormalTrimItems(
  allItems: TimelineItem[],
  currentItem: TimelineItem,
  trimmedItemIds: string[],
): TimelineItem[] {
  const normalTrimItems = trimmedItemIds
    .map((trimmedItemId) => allItems.find((candidate) => candidate.id === trimmedItemId))
    .filter((candidate): candidate is TimelineItem => candidate !== undefined)
  if (normalTrimItems.length === 0) normalTrimItems.push(currentItem)
  return normalTrimItems
}

function findRollingNeighborId(
  currentItem: TimelineItem,
  handle: TrimHandle,
  allItems: TimelineItem[],
  transitions: Transition[],
): string | null {
  const neighbor = findHandleNeighborWithTransitions(currentItem, handle, allItems, transitions)
  return neighbor ? neighbor.id : null
}

function addSegmentFamilyExclusions(
  snapExcludeIds: Set<string>,
  currentItem: TimelineItem,
  allItems: TimelineItem[],
): void {
  if (!currentItem.originId) return
  for (const other of allItems) {
    if (
      other.id === currentItem.id ||
      other.trackId !== currentItem.trackId ||
      other.originId !== currentItem.originId
    ) {
      continue
    }
    snapExcludeIds.add(other.id)
  }
}

function forEachDownstreamSameTrackItem(
  currentItem: TimelineItem,
  allItems: TimelineItem[],
  visit: (other: TimelineItem) => void,
): void {
  const currentEnd = currentItem.from + currentItem.durationInFrames
  for (const other of allItems) {
    if (other.id === currentItem.id || other.trackId !== currentItem.trackId) continue
    if (other.from >= currentEnd) visit(other)
  }
}

function addDownstreamExclusions(
  snapExcludeIds: Set<string>,
  currentItem: TimelineItem,
  allItems: TimelineItem[],
): void {
  forEachDownstreamSameTrackItem(currentItem, allItems, (other) => {
    snapExcludeIds.add(other.id)
  })
}

function addTransitionExclusions(
  snapExcludeIds: Set<string>,
  currentItem: TimelineItem,
  transitions: Transition[],
): void {
  for (const t of transitions) {
    if (t.leftClipId === currentItem.id) snapExcludeIds.add(t.rightClipId)
    if (t.rightClipId === currentItem.id) snapExcludeIds.add(t.leftClipId)
  }
}

function buildTrimSnapExclusions(options: {
  trimmedItemIds: string[]
  currentItem: TimelineItem
  neighborId: string | null
  isRippleEdit: boolean
  allItems: TimelineItem[]
  transitions: Transition[]
}): Set<string> {
  const { trimmedItemIds, currentItem, neighborId, isRippleEdit, allItems, transitions } = options
  const snapExcludeIds = new Set<string>(trimmedItemIds)
  snapExcludeIds.add(currentItem.id)
  if (neighborId) snapExcludeIds.add(neighborId)
  if (!isRippleEdit) return snapExcludeIds
  addSegmentFamilyExclusions(snapExcludeIds, currentItem, allItems)
  addDownstreamExclusions(snapExcludeIds, currentItem, allItems)
  addTransitionExclusions(snapExcludeIds, currentItem, transitions)
  return snapExcludeIds
}

function snapTrimDeltaToEdge(options: {
  handle: TrimHandle
  initialFrom: number
  initialEnd: number
  deltaFrames: number
  findSnapForFrame: SnapFrameResolver
  snapExcludeIds: Set<string>
}): { deltaFrames: number; snapTarget: SnapTarget | null } {
  const { handle, initialFrom, initialEnd, findSnapForFrame, snapExcludeIds } = options
  const targetEdgeFrame =
    handle === 'start' ? initialFrom + options.deltaFrames : initialEnd + options.deltaFrames

  const { snappedFrame, snapTarget } = findSnapForFrame(
    targetEdgeFrame,
    snapExcludeIds.size > 0 ? snapExcludeIds : undefined,
  )

  if (!snapTarget) return { deltaFrames: options.deltaFrames, snapTarget }
  if (handle === 'start') {
    return { deltaFrames: snappedFrame - initialFrom, snapTarget }
  }
  return { deltaFrames: snappedFrame - initialEnd, snapTarget }
}

function clampTrimItemToSource(
  prev: TrimClampResult,
  trimConstraintItem: TimelineItem,
  handle: TrimHandle,
  fps: number,
): TrimClampResult {
  const { clampedAmount } = clampTrimAmount(trimConstraintItem, handle, prev.deltaFrames, fps)
  if (clampedAmount === prev.deltaFrames) return prev
  return { deltaFrames: clampedAmount, isConstrained: true, constraintLabel: 'no handle' }
}

function clampTrimItemToNeighbors(
  prev: TrimClampResult,
  options: {
    trimConstraintItem: TimelineItem
    currentItem: TimelineItem
    handle: TrimHandle
    isRollingEdit: boolean
    allItems: TimelineItem[]
    transitions: Transition[]
    destroyTransitionAtHandle: boolean
    neighborId: string | null
  },
): TrimClampResult {
  const {
    trimConstraintItem,
    currentItem,
    handle,
    isRollingEdit,
    allItems,
    transitions,
    destroyTransitionAtHandle,
    neighborId,
  } = options
  const transitionLinkedIds = new Set<string>()
  if (!destroyTransitionAtHandle || trimConstraintItem.id !== currentItem.id) {
    for (const t of transitions) {
      if (t.leftClipId === trimConstraintItem.id) transitionLinkedIds.add(t.rightClipId)
      if (t.rightClipId === trimConstraintItem.id) transitionLinkedIds.add(t.leftClipId)
    }
  }
  if (isRollingEdit && neighborId) {
    transitionLinkedIds.add(neighborId)
  }
  const adjacentClamped = clampToAdjacentItems(
    trimConstraintItem,
    handle,
    prev.deltaFrames,
    allItems,
    transitionLinkedIds,
  )
  if (adjacentClamped === prev.deltaFrames) return prev
  return { deltaFrames: adjacentClamped, isConstrained: true, constraintLabel: 'neighbor limit' }
}

function clampTrimDeltaToSourcesAndNeighbors(
  prev: TrimClampResult,
  options: {
    normalTrimItems: TimelineItem[]
    currentItem: TimelineItem
    handle: TrimHandle
    fps: number
    isRollingEdit: boolean
    isRippleEdit: boolean
    allItems: TimelineItem[]
    transitions: Transition[]
    destroyTransitionAtHandle: boolean
    neighborId: string | null
  },
): TrimClampResult {
  const {
    normalTrimItems,
    currentItem,
    handle,
    fps,
    isRollingEdit,
    isRippleEdit,
    allItems,
    transitions,
    destroyTransitionAtHandle,
    neighborId,
  } = options
  let result = prev
  const trimConstraintItems = isRollingEdit || isRippleEdit ? [currentItem] : normalTrimItems
  for (const trimConstraintItem of trimConstraintItems) {
    result = clampTrimItemToSource(result, trimConstraintItem, handle, fps)
    if (isRippleEdit) continue
    result = clampTrimItemToNeighbors(result, {
      trimConstraintItem,
      currentItem,
      handle,
      isRollingEdit,
      allItems,
      transitions,
      destroyTransitionAtHandle,
      neighborId,
    })
  }
  return result
}

function clampRollingEditDelta(
  prev: TrimClampResult,
  options: {
    currentItem: TimelineItem
    handle: TrimHandle
    neighborId: string
    allItems: TimelineItem[]
    transitions: Transition[]
    keyframesByItemId: ReturnType<typeof useKeyframesStore.getState>['keyframesByItemId']
    fps: number
  },
): TrimClampResult {
  const { currentItem, handle, neighborId, allItems, transitions, keyframesByItemId, fps } = options
  let { deltaFrames, isConstrained, constraintLabel } = prev
  const neighbor = allItems.find((i) => i.id === neighborId)!
  if (handle === 'end') {
    const { clampedAmount: neighborClamped } = clampTrimAmount(neighbor, 'start', deltaFrames, fps)
    if (Math.abs(neighborClamped) < Math.abs(deltaFrames)) {
      isConstrained = true
      constraintLabel = 'cut limit'
      deltaFrames = neighborClamped
    }
  } else {
    const { clampedAmount: neighborClamped } = clampTrimAmount(neighbor, 'end', deltaFrames, fps)
    if (Math.abs(neighborClamped) < Math.abs(deltaFrames)) {
      isConstrained = true
      constraintLabel = 'cut limit'
      deltaFrames = neighborClamped
    }
  }

  const transitionClamped = clampRollingTrimDeltaToPreserveEditState(
    currentItem,
    handle,
    deltaFrames,
    neighbor,
    allItems,
    transitions,
    keyframesByItemId,
    fps,
  )
  if (transitionClamped !== deltaFrames) {
    isConstrained = true
    constraintLabel = 'transition limit'
    deltaFrames = transitionClamped
  }
  return { deltaFrames, isConstrained, constraintLabel }
}

function clampRippleEditDelta(
  prev: TrimClampResult,
  options: {
    currentItem: TimelineItem
    handle: TrimHandle
    allItems: TimelineItem[]
    transitions: Transition[]
    keyframesByItemId: ReturnType<typeof useKeyframesStore.getState>['keyframesByItemId']
    fps: number
    destroyTransitionAtHandle: boolean
  },
): TrimClampResult {
  const {
    currentItem,
    handle,
    allItems,
    transitions,
    keyframesByItemId,
    fps,
    destroyTransitionAtHandle,
  } = options
  let { deltaFrames, isConstrained, constraintLabel } = prev
  const transitionAtHandle = destroyTransitionAtHandle
    ? getTransitionBridgeAtHandle(transitions, currentItem.id, handle)
    : null
  const preservedTransitions = transitionAtHandle
    ? transitions.filter((transition) => transition.id !== transitionAtHandle.id)
    : transitions
  const transitionClamped = clampRippleTrimDeltaToPreserveEditState(
    currentItem,
    handle,
    deltaFrames,
    allItems,
    preservedTransitions,
    keyframesByItemId,
    fps,
  )
  if (transitionClamped !== deltaFrames) {
    isConstrained = true
    constraintLabel = 'transition limit'
    deltaFrames = transitionClamped
  }
  return { deltaFrames, isConstrained, constraintLabel }
}

function syncRollingEditPreview(options: {
  itemId: string
  neighborId: string | null
  handle: TrimHandle
  deltaFrames: number
  isConstrained: boolean
}): void {
  const { itemId, neighborId, handle, deltaFrames, isConstrained } = options
  if (neighborId) {
    const previewStore = useRollingEditPreviewStore.getState()
    if (
      previewStore.trimmedItemId !== itemId ||
      previewStore.neighborItemId !== neighborId ||
      previewStore.handle !== handle
    ) {
      previewStore.setPreview({
        trimmedItemId: itemId,
        neighborItemId: neighborId,
        handle,
        neighborDelta: deltaFrames,
        constrained: isConstrained,
      })
    } else if (
      previewStore.neighborDelta !== deltaFrames ||
      previewStore.constrained !== isConstrained
    ) {
      previewStore.setNeighborDelta(deltaFrames, isConstrained)
    }
  } else {
    const previewStore = useRollingEditPreviewStore.getState()
    if (previewStore.trimmedItemId) {
      previewStore.clearPreview()
    }
  }
}

function computeRippleShift(handle: TrimHandle, deltaFrames: number): number {
  return handle === 'end' ? deltaFrames : -deltaFrames
}

function collectRippleDownstreamIds(
  currentItem: TimelineItem,
  allItems: TimelineItem[],
  transitions: Transition[],
): Set<string> {
  const dsIds = new Set<string>()
  forEachDownstreamSameTrackItem(currentItem, allItems, (other) => {
    dsIds.add(other.id)
  })
  for (const t of transitions) {
    if (t.leftClipId === currentItem.id) dsIds.add(t.rightClipId)
  }
  return dsIds
}

function syncRippleEditPreview(options: {
  isRippleEdit: boolean
  itemId: string
  handle: TrimHandle
  currentItem: TimelineItem
  deltaFrames: number
  allItems: TimelineItem[]
  transitions: Transition[]
}): void {
  const { isRippleEdit, itemId, handle, currentItem, deltaFrames, allItems, transitions } = options
  if (!isRippleEdit) {
    const rippleStore = useRippleEditPreviewStore.getState()
    if (rippleStore.trimmedItemId) {
      rippleStore.clearPreview()
    }
    return
  }
  const rippleShift = computeRippleShift(handle, deltaFrames)

  const rippleStore = useRippleEditPreviewStore.getState()
  if (
    rippleStore.trimmedItemId !== itemId ||
    rippleStore.handle !== handle ||
    rippleStore.trackId !== currentItem.trackId
  ) {
    rippleStore.setPreview({
      trimmedItemId: itemId,
      handle,
      trackId: currentItem.trackId,
      downstreamItemIds: collectRippleDownstreamIds(currentItem, allItems, transitions),
      delta: rippleShift,
      trimDelta: deltaFrames,
    })
  } else if (rippleStore.delta !== rippleShift || rippleStore.trimDelta !== deltaFrames) {
    rippleStore.setDeltas(rippleShift, deltaFrames)
  }
}

function syncTransitionBreakPreview(options: {
  destroyTransitionAtHandle: boolean
  itemId: string
  handle: TrimHandle
  deltaFrames: number
}): void {
  const { destroyTransitionAtHandle, itemId, handle, deltaFrames } = options
  if (destroyTransitionAtHandle && handle) {
    const transitionBreakStore = useTransitionBreakPreviewStore.getState()
    if (transitionBreakStore.itemId !== itemId || transitionBreakStore.handle !== handle) {
      transitionBreakStore.setPreview({
        itemId,
        handle,
        delta: deltaFrames,
      })
    } else if (transitionBreakStore.delta !== deltaFrames) {
      transitionBreakStore.setDelta(deltaFrames)
    }
  } else {
    const transitionBreakStore = useTransitionBreakPreviewStore.getState()
    if (transitionBreakStore.itemId) {
      transitionBreakStore.clearPreview()
    }
  }
}

function buildRollingCounterpartUpdates(options: {
  linkedSelectionEnabled: boolean
  handle: TrimHandle
  allItems: TimelineItem[]
  currentItemId: string
  neighborId: string
  deltaFrames: number
  fps: number
}): PreviewItemUpdate[] {
  const { linkedSelectionEnabled, handle, allItems, currentItemId, neighborId, deltaFrames, fps } =
    options
  const counterpartPair = linkedSelectionEnabled
    ? handle === 'end'
      ? getSynchronizedLinkedCounterpartPair(allItems, currentItemId, neighborId)
      : getSynchronizedLinkedCounterpartPair(allItems, neighborId, currentItemId)
    : null
  if (!counterpartPair) return []
  if (getEditLockedTrackIds(useItemsStore.getState().tracks).includes(counterpartPair.leftCounterpart.trackId)) return []
  return [
    applyTrimEndPreview(counterpartPair.leftCounterpart, deltaFrames, fps),
    applyTrimStartPreview(counterpartPair.rightCounterpart, deltaFrames, fps),
  ]
}

function buildRippleCompanionUpdates(
  synchronizedItems: TimelineItem[],
  currentItem: TimelineItem,
  handle: TrimHandle,
  deltaFrames: number,
  fps: number,
): PreviewItemUpdate[] {
  const linkedCompanions = synchronizedItems.filter(
    (linkedItem) => linkedItem.id !== currentItem.id,
  )
  return linkedCompanions.map((linkedItem) =>
    handle === 'end'
      ? applyTrimEndPreview(linkedItem, deltaFrames, fps)
      : {
          ...applyTrimStartPreview(linkedItem, deltaFrames, fps),
          from: linkedItem.from,
        },
  )
}

function collectTransitionRightIds(transitions: Transition[], itemId: string): Set<string> {
  const ids = new Set<string>()
  for (const transition of transitions) {
    if (transition.leftClipId === itemId) ids.add(transition.rightClipId)
  }
  return ids
}

function isRippleShiftTarget(
  candidate: TimelineItem,
  synchronizedItem: TimelineItem,
  synchronizedIds: Set<string>,
  transitionNeighborIds: Set<string>,
): boolean {
  if (synchronizedIds.has(candidate.id)) return false
  if (candidate.trackId !== synchronizedItem.trackId) return false
  const synchronizedOldEnd = synchronizedItem.from + synchronizedItem.durationInFrames
  return candidate.from >= synchronizedOldEnd || transitionNeighborIds.has(candidate.id)
}

function collectRippleShiftTargets(
  synchronizedItems: TimelineItem[],
  allItems: TimelineItem[],
  transitions: Transition[],
  rippleShift: number,
): Map<string, number> {
  const synchronizedIds = new Set(synchronizedItems.map((linkedItem) => linkedItem.id))
  const baseDeltaByItemId = new Map<string, number>()
  for (const synchronizedItem of synchronizedItems) {
    const transitionNeighborIds = collectTransitionRightIds(transitions, synchronizedItem.id)
    for (const candidate of allItems) {
      if (
        isRippleShiftTarget(candidate, synchronizedItem, synchronizedIds, transitionNeighborIds)
      ) {
        baseDeltaByItemId.set(candidate.id, rippleShift)
      }
    }
  }
  return baseDeltaByItemId
}

function buildRippleDownstreamMoveUpdates(
  synchronizedItems: TimelineItem[],
  allItems: TimelineItem[],
  currentItem: TimelineItem,
  transitions: Transition[],
  rippleShift: number,
): PreviewItemUpdate[] {
  if (rippleShift === 0 || synchronizedItems.length < 2) return []
  const allItemsById = new Map(allItems.map((item) => [item.id, item]))
  const baseDeltaByItemId = collectRippleShiftTargets(
    synchronizedItems,
    allItems,
    transitions,
    rippleShift,
  )
  return (
    buildSynchronizedLinkedMoveUpdates(allItems, baseDeltaByItemId)
      .filter((update) => allItemsById.get(update.id)?.trackId !== currentItem.trackId)
      .map((update) => {
        const sourceItem = allItemsById.get(update.id)
        return sourceItem ? applyMovePreview(sourceItem, update.from - sourceItem.from) : null
      })
      .filter((update): update is NonNullable<typeof update> => update !== null)
  )
}

/**
 * Sync-locked tracks gain or lose the ripple's frames at the edit point, as the session's
 * `rippleTrim` cuts them: the clip's start for a start edge, its end for an end edge.
 */
function buildRippleSyncLockUpdates(options: {
  synchronizedItems: TimelineItem[]
  currentItem: TimelineItem
  handle: TrimHandle
  allItems: TimelineItem[]
  tracks: ReturnType<typeof useItemsStore.getState>['tracks']
  rippleShift: number
}): PreviewItemUpdate[] {
  const { synchronizedItems, currentItem, handle, allItems, tracks, rippleShift } = options
  if (rippleShift === 0) return []
  const editedTrackIds = new Set(synchronizedItems.map((linkedItem) => linkedItem.trackId))
  const editPoint =
    handle === 'start' ? currentItem.from : currentItem.from + currentItem.durationInFrames
  return rippleShift < 0
    ? buildRemovedIntervalPreviewUpdatesForSyncLockedTracks({
        items: allItems,
        tracks,
        editedTrackIds,
        intervals: [
          handle === 'start'
            ? { start: editPoint, end: editPoint - rippleShift }
            : { start: editPoint + rippleShift, end: editPoint },
        ],
      })
    : buildInsertedGapPreviewUpdatesForSyncLockedTracks({
        items: allItems,
        tracks,
        editedTrackIds,
        cutFrame: editPoint,
        amount: rippleShift,
      })
}

function buildRippleLinkedUpdates(options: {
  linkedSelectionEnabled: boolean
  handle: TrimHandle
  allItems: TimelineItem[]
  currentItem: TimelineItem
  deltaFrames: number
  fps: number
  transitions: Transition[]
  tracks: ReturnType<typeof useItemsStore.getState>['tracks']
}): PreviewItemUpdate[] {
  const {
    linkedSelectionEnabled,
    handle,
    allItems,
    currentItem,
    deltaFrames,
    fps,
    transitions,
    tracks,
  } = options
  const synchronizedItems = linkedSelectionEnabled ? getTrimPreviewItems(allItems, currentItem.id) : [currentItem]
  const rippleShift = computeRippleShift(handle, deltaFrames)
  return [
    ...buildRippleCompanionUpdates(synchronizedItems, currentItem, handle, deltaFrames, fps),
    ...buildRippleDownstreamMoveUpdates(
      synchronizedItems,
      allItems,
      currentItem,
      transitions,
      rippleShift,
    ),
    ...buildRippleSyncLockUpdates({
      synchronizedItems,
      currentItem,
      handle,
      allItems,
      tracks,
      rippleShift,
    }),
  ]
}

function buildNormalTrimUpdates(options: {
  handle: TrimHandle
  normalTrimItems: TimelineItem[]
  currentItemId: string
  deltaFrames: number
  fps: number
  allItems: TimelineItem[]
}): PreviewItemUpdate[] {
  const { handle, normalTrimItems, currentItemId, deltaFrames, fps, allItems } = options
  const linkedPreviewUpdates: PreviewItemUpdate[] = []
  const captionClipBounds: Array<{ id: string; from: number; durationInFrames: number }> = []

  for (const linkedItem of normalTrimItems) {
    const previewUpdate =
      handle === 'end'
        ? applyTrimEndPreview(linkedItem, deltaFrames, fps)
        : applyTrimStartPreview(linkedItem, deltaFrames, fps)

    const previewDuration = previewUpdate.durationInFrames ?? linkedItem.durationInFrames
    const isShorter = previewDuration < linkedItem.durationInFrames
    if (isShorter) {
      captionClipBounds.push({
        id: linkedItem.id,
        from: previewUpdate.from ?? linkedItem.from,
        durationInFrames: previewDuration,
      })
    }

    if (linkedItem.id === currentItemId) continue
    linkedPreviewUpdates.push(previewUpdate)
  }

  linkedPreviewUpdates.push(
    ...buildAttachedCaptionBoundsPreviewUpdates(allItems, captionClipBounds),
  )
  return linkedPreviewUpdates
}

interface TrimStartModes {
  forcedMode: 'rolling' | 'ripple' | null
  destroyTransitionAtHandle: boolean
  wantsRolling: boolean
  wantsRipple: boolean
}

function resolveTrimStartModes(
  e: React.MouseEvent,
  options?: {
    forcedMode?: 'rolling' | 'ripple' | null
    destroyTransitionAtHandle?: boolean
  },
): TrimStartModes {
  const forcedMode = options?.forcedMode ?? null
  const modifierRolling = e.altKey && !e.shiftKey
  return {
    forcedMode,
    destroyTransitionAtHandle: options?.destroyTransitionAtHandle ?? false,
    wantsRolling: forcedMode === 'rolling' || (forcedMode === null && modifierRolling),
    wantsRipple: forcedMode === 'ripple' || (forcedMode === null && e.shiftKey),
  }
}

function filterVerticallyAlignedTrimItemIds(
  unlockedTrimItemIds: string[],
  currentItem: TimelineItem,
  handle: TrimHandle,
  allItems: TimelineItem[],
): string[] {
  const anchorTrimEdge =
    handle === 'start' ? currentItem.from : currentItem.from + currentItem.durationInFrames
  return unlockedTrimItemIds.filter((trimmedItemId) => {
    if (trimmedItemId === currentItem.id) return true
    const trimmedItem = allItems.find((candidate) => candidate.id === trimmedItemId)
    if (!trimmedItem) return false
    const trimmedItemEdge =
      handle === 'start' ? trimmedItem.from : trimmedItem.from + trimmedItem.durationInFrames
    return areTrimEdgesAligned(anchorTrimEdge, trimmedItemEdge)
  })
}

function resolveTrimItemIds(
  currentItem: TimelineItem,
  handle: TrimHandle,
  allItems: TimelineItem[],
): string[] {
  const selectedItemIds = useSelectionStore.getState().selectedItemIds
  const baseTrimItemIds = selectedItemIds.includes(currentItem.id)
    ? selectedItemIds
    : [currentItem.id]
  const expandedTrimItemIds = useEditorStore.getState().linkedSelectionEnabled
    ? expandSelectionWithLinkedItems(allItems, baseTrimItemIds)
    : baseTrimItemIds
  const unlockedTrimItemIds = filterUnlockedItemIds(
    allItems,
    resolveEffectiveTrackStates(useItemsStore.getState().tracks),
    expandedTrimItemIds,
  )
  const verticallyAlignedTrimItemIds = filterVerticallyAlignedTrimItemIds(
    unlockedTrimItemIds,
    currentItem,
    handle,
    allItems,
  )
  return verticallyAlignedTrimItemIds.includes(currentItem.id)
    ? verticallyAlignedTrimItemIds
    : [currentItem.id]
}

function initTrimStartPreviews(options: {
  wantsRolling: boolean
  neighborId: string | null
  itemId: string
  handle: TrimHandle
  destroyTransitionAtHandle: boolean
}): void {
  const { wantsRolling, neighborId, itemId, handle, destroyTransitionAtHandle } = options
  if (wantsRolling && neighborId) {
    useRollingEditPreviewStore.getState().setPreview({
      trimmedItemId: itemId,
      neighborItemId: neighborId,
      handle,
      neighborDelta: 0,
    })
  }

  if (destroyTransitionAtHandle) {
    useTransitionBreakPreviewStore.getState().setPreview({
      itemId,
      handle,
      delta: 0,
    })
  } else {
    useTransitionBreakPreviewStore.getState().clearPreview()
  }
}

function resolveBrokenTransitionIds(state: TrimState, itemId: string): string[] {
  if (!state.destroyTransitionAtHandle || !state.handle) return []
  return useTransitionsStore
    .getState()
    .transitions.filter((transition) =>
      state.handle === 'start'
        ? transition.rightClipId === itemId
        : transition.leftClipId === itemId,
    )
    .map((transition) => transition.id)
}

/**
 * Commits the drag through the Rust session and returns the pending promise so the caller keeps
 * its drag previews up until the session's projected timeline replaces them.
 */
function commitTrimStateToStore(itemId: string, state: TrimState): Promise<void> | undefined {
  const deltaFrames = state.currentDelta
  if (deltaFrames === 0) return undefined
  if (state.destroyTransitionAtHandle && state.handle) {
    return trimItemBreakingTransition(
      itemId,
      state.handle,
      deltaFrames,
      resolveBrokenTransitionIds(state, itemId),
      { itemIds: state.trimmedItemIds },
    )
  }
  if (state.isRippleEdit) {
    return rippleTrimItem(itemId, state.handle!, deltaFrames)
  }
  if (state.isRollingEdit && state.neighborId) {
    return state.handle === 'end'
      ? rollingTrimItems(itemId, state.neighborId, deltaFrames)
      : rollingTrimItems(state.neighborId, itemId, deltaFrames)
  }
  if (state.handle === 'start') {
    return trimSelectedItemStarts(itemId, deltaFrames, { itemIds: state.trimmedItemIds })
  }
  if (state.handle === 'end') {
    return trimSelectedItemEnds(itemId, deltaFrames, { itemIds: state.trimmedItemIds })
  }
  return undefined
}

/**
 * Holds the dragged clip at its dropped edge inside `useLinkedEditPreviewStore` while an async
 * non-ripple session trim is in flight, preventing a 1-frame snap-back when `isTrimming` clears.
 */
export function holdTrimmedItemPreviewAfterMouseUp(options: {
  pending: Promise<unknown> | undefined
  handle: TrimHandle | null
  deltaFrames: number
  isRippleEdit: boolean
  itemBeforeCommit: TimelineItem
  itemAfterCommit: TimelineItem
  fps: number
}): void {
  const { pending, handle, deltaFrames, isRippleEdit, itemBeforeCommit, itemAfterCommit, fps } =
    options
  if (!pending || !handle || deltaFrames === 0 || isRippleEdit) return
  const awaitsAsyncProjection =
    itemAfterCommit.from === itemBeforeCommit.from &&
    itemAfterCommit.durationInFrames === itemBeforeCommit.durationInFrames
  if (!awaitsAsyncProjection) return
  const currentUpdate =
    handle === 'end'
      ? applyTrimEndPreview(itemBeforeCommit, deltaFrames, fps)
      : applyTrimStartPreview(itemBeforeCommit, deltaFrames, fps)
  const existing = Object.values(useLinkedEditPreviewStore.getState().updatesById).filter(
    (update) => update.id !== itemBeforeCommit.id,
  )
  useLinkedEditPreviewStore.getState().setUpdates([...existing, currentUpdate])
}

function clearTrimPreviews(): void {
  useRollingEditPreviewStore.getState().clearPreview()
  useRippleEditPreviewStore.getState().clearPreview()
  useTransitionBreakPreviewStore.getState().clearPreview()
  useLinkedEditPreviewStore.getState().clear()
}

export function useTimelineTrim(
  item: TimelineItem,
  timelineDuration: number,
  trackLocked: boolean = false,
) {
  const {
    pixelsToTime,
    fps,
    setDragState,
    setActiveSnapTarget,
    getMagneticSnapTargets,
    getSnapThresholdFrames,
    isSnapEnabled,
  } = useDragInteractionPreamble(item, timelineDuration)

  const getItemFromStore = useCallback(() => {
    return useItemsStore.getState().items.find((i) => i.id === item.id) ?? item
  }, [item])

  const [trimState, setTrimState] = useState<TrimState>({
    isTrimming: false,
    handle: null,
    startX: 0,
    initialFrom: 0,
    initialDuration: 0,
    currentDelta: 0,
    isRollingEdit: false,
    isRippleEdit: false,
    neighborId: null,
    forcedMode: null,
    isConstrained: false,
    constraintLabel: null,
    destroyTransitionAtHandle: false,
    trimmedItemIds: [],
  })

  const trimStateRef = useRef(trimState)
  trimStateRef.current = trimState

  const altKeyRef = useRef(false)
  const shiftKeyRef = useRef(false)

  /** Generation of this hook's latest drag (`beginEditPreviewDrag`). */
  const dragGenerationRef = useRef(0)

  const prevSnapTargetRef = useRef<{ frame: number; type: string } | null>(null)
  const magneticSnapTargetsRef = useRef<SnapTarget[]>([])

  const findSnapForFrame = useCallback(
    (
      targetFrame: number,
      excludeItemIds?: Set<string>,
    ): { snappedFrame: number; snapTarget: SnapTarget | null } => {
      if (!isSnapEnabled()) {
        return { snappedFrame: targetFrame, snapTarget: null }
      }

      const targets = magneticSnapTargetsRef.current
      if (targets.length === 0) {
        return { snappedFrame: targetFrame, snapTarget: null }
      }

      const nearestTarget = findNearestSnapTargetExcluding(
        targetFrame,
        targets,
        getSnapThresholdFrames(),
        excludeItemIds,
      )

      if (nearestTarget) {
        return { snappedFrame: nearestTarget.frame, snapTarget: nearestTarget }
      }

      return { snappedFrame: targetFrame, snapTarget: null }
    },
    [getSnapThresholdFrames, isSnapEnabled],
  )

  const handleMouseMove = useCallback(
    (e: MouseEvent) => {
      if (!trimStateRef.current.isTrimming || trackLocked) return
      const snapshot = trimStateRef.current
      const { handle, initialFrom, initialDuration } = snapshot
      if (!handle) return

      const drag: TrimPointerDrag = {
        handle,
        initialFrom,
        initialDuration,
        forcedMode: snapshot.forcedMode,
        trimmedItemIds: snapshot.trimmedItemIds,
        destroyTransitionAtHandle: snapshot.destroyTransitionAtHandle,
        altKey: altKeyRef.current,
        shiftKey: shiftKeyRef.current,
      }
      const { isRollingEdit, isRippleEdit } = resolveTrimEditModes(drag)
      const allItems = useItemsStore.getState().items
      const transitions = useTransitionsStore.getState().transitions
      const keyframesByItemId = useKeyframesStore.getState().keyframesByItemId
      const tracks = resolveEffectiveTrackStates(useItemsStore.getState().tracks)
      const currentItem = getItemFromStore()
      const normalTrimItems = resolveNormalTrimItems(allItems, currentItem, drag.trimmedItemIds)
      const neighborId = isRollingEdit
        ? findRollingNeighborId(currentItem, handle, allItems, transitions)
        : null

      const snapExcludeIds = buildTrimSnapExclusions({
        trimmedItemIds: drag.trimmedItemIds,
        currentItem,
        neighborId,
        isRippleEdit,
        allItems,
        transitions,
      })
      const initialEnd = initialFrom + initialDuration
      const snapped = snapTrimDeltaToEdge({
        handle,
        initialFrom,
        initialEnd,
        deltaFrames: Math.round(pixelsToTime(e.clientX - snapshot.startX) * fps),
        findSnapForFrame,
        snapExcludeIds,
      })

      let clamped: TrimClampResult = {
        deltaFrames: snapped.deltaFrames,
        isConstrained: false,
        constraintLabel: null,
      }
      clamped = clampTrimDeltaToSourcesAndNeighbors(clamped, {
        normalTrimItems,
        currentItem,
        handle,
        fps,
        isRollingEdit,
        isRippleEdit,
        allItems,
        transitions,
        destroyTransitionAtHandle: drag.destroyTransitionAtHandle,
        neighborId,
      })

      if (isRollingEdit && neighborId) {
        clamped = clampRollingEditDelta(clamped, {
          currentItem,
          handle,
          neighborId,
          allItems,
          transitions,
          keyframesByItemId,
          fps,
        })
      }

      if (isRippleEdit) {
        clamped = clampRippleEditDelta(clamped, {
          currentItem,
          handle,
          allItems,
          transitions,
          keyframesByItemId,
          fps,
          destroyTransitionAtHandle: drag.destroyTransitionAtHandle,
        })
      }
      const { deltaFrames, isConstrained, constraintLabel } = clamped

      syncRollingEditPreview({
        itemId: item.id,
        neighborId,
        handle,
        deltaFrames,
        isConstrained,
      })

      syncRippleEditPreview({
        isRippleEdit,
        itemId: item.id,
        handle,
        currentItem,
        deltaFrames,
        allItems,
        transitions,
      })
      syncTransitionBreakPreview({
        destroyTransitionAtHandle: drag.destroyTransitionAtHandle,
        itemId: item.id,
        handle,
        deltaFrames,
      })

      const isRolling = isRollingEdit && neighborId !== null
      const linkedPreviewUpdates: PreviewItemUpdate[] = []
      const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled

      if (isRolling && neighborId) {
        linkedPreviewUpdates.push(
          ...buildRollingCounterpartUpdates({
            linkedSelectionEnabled,
            handle,
            allItems,
            currentItemId: currentItem.id,
            neighborId,
            deltaFrames,
            fps,
          }),
        )
      } else if (isRippleEdit) {
        linkedPreviewUpdates.push(
          ...buildRippleLinkedUpdates({
            linkedSelectionEnabled,
            handle,
            allItems,
            currentItem,
            deltaFrames,
            fps,
            transitions,
            tracks,
          }),
        )
      } else {
        linkedPreviewUpdates.push(
          ...buildNormalTrimUpdates({
            handle,
            normalTrimItems,
            currentItemId: currentItem.id,
            deltaFrames,
            fps,
            allItems,
          }),
        )
      }

      useLinkedEditPreviewStore.getState().setUpdates(linkedPreviewUpdates)

      if (
        deltaFrames !== trimStateRef.current.currentDelta ||
        isRolling !== trimStateRef.current.isRollingEdit ||
        isRippleEdit !== trimStateRef.current.isRippleEdit ||
        neighborId !== trimStateRef.current.neighborId ||
        isConstrained !== trimStateRef.current.isConstrained ||
        constraintLabel !== trimStateRef.current.constraintLabel
      ) {
        const nextTrimState = {
          ...trimStateRef.current,
          currentDelta: deltaFrames,
          isRollingEdit: isRolling,
          isRippleEdit,
          neighborId: neighborId,
          isConstrained,
          constraintLabel,
        }
        trimStateRef.current = nextTrimState
        setTrimState(nextTrimState)
      }

      setActiveSnapTargetIfChanged({
        previousRef: prevSnapTargetRef,
        snapTarget: snapped.snapTarget,
        setActiveSnapTarget,
      })
    },
    [
      pixelsToTime,
      fps,
      trackLocked,
      findSnapForFrame,
      setActiveSnapTarget,
      item.id,
      getItemFromStore,
    ],
  )

  const handleMouseUp = useCallback(() => {
    const state = trimStateRef.current
    if (!state.isTrimming) return
    const itemBeforeCommit = getItemFromStore()
    const pending = commitTrimStateToStore(item.id, state)
    holdTrimmedItemPreviewAfterMouseUp({
      pending,
      handle: state.handle,
      deltaFrames: state.currentDelta,
      isRippleEdit: state.isRippleEdit,
      itemBeforeCommit,
      itemAfterCommit: getItemFromStore(),
      fps,
    })
    clearEditPreviewsAfter(dragGenerationRef.current, pending, clearTrimPreviews)

    setActiveSnapTarget(null)
    setDragState(null)
    prevSnapTargetRef.current = null
    magneticSnapTargetsRef.current = []

    altKeyRef.current = false
    shiftKeyRef.current = false

    setTrimState({
      isTrimming: false,
      handle: null,
      startX: 0,
      initialFrom: 0,
      initialDuration: 0,
      currentDelta: 0,
      isRollingEdit: false,
      isRippleEdit: false,
      neighborId: null,
      forcedMode: null,
      isConstrained: false,
      constraintLabel: null,
      destroyTransitionAtHandle: false,
      trimmedItemIds: [],
    })
  }, [fps, getItemFromStore, item.id, setActiveSnapTarget, setDragState])

  useEffect(() => {
    if (trimState.isTrimming) {
      const coalescedMouseMove = createRafCoalescedCallback(handleMouseMove)
      const handleCoalescedMouseUp = () => {
        coalescedMouseMove.flush()
        handleMouseUp()
      }
      const handleKeyDown = (e: KeyboardEvent) => {
        if (e.key === 'Alt') {
          e.preventDefault()
          altKeyRef.current = true
        }
        if (e.key === 'Shift') {
          shiftKeyRef.current = true
        }
      }
      const handleKeyUp = (e: KeyboardEvent) => {
        if (e.key === 'Alt') altKeyRef.current = false
        if (e.key === 'Shift') shiftKeyRef.current = false
      }

      window.addEventListener('mousemove', coalescedMouseMove.queue)
      window.addEventListener('mouseup', handleCoalescedMouseUp)
      window.addEventListener('keydown', handleKeyDown)
      window.addEventListener('keyup', handleKeyUp)

      return () => {
        window.removeEventListener('mousemove', coalescedMouseMove.queue)
        window.removeEventListener('mouseup', handleCoalescedMouseUp)
        coalescedMouseMove.cancel()
        window.removeEventListener('keydown', handleKeyDown)
        window.removeEventListener('keyup', handleKeyUp)
        magneticSnapTargetsRef.current = []
      }
    }
  }, [trimState.isTrimming, handleMouseMove, handleMouseUp])

  useEffect(
    () => () => {
      if (trimStateRef.current.isTrimming) {
        clearTrimPreviews()
        useSelectionStore.getState().setDragState(null)
      }
      magneticSnapTargetsRef.current = []
    },
    [],
  )

  const handleTrimStart = useCallback(
    (
      e: React.MouseEvent,
      handle: TrimHandle,
      options?: {
        forcedMode?: 'rolling' | 'ripple' | null
        destroyTransitionAtHandle?: boolean
      },
    ) => {
      if (e.button !== 0) return
      if (trackLocked) return

      e.stopPropagation()
      e.preventDefault()
      commitPreviewFrameToCurrentFrame()

      const { forcedMode, destroyTransitionAtHandle, wantsRolling, wantsRipple } =
        resolveTrimStartModes(e, options)
      // Ripple and roll go through the session, which cannot apply them while the engine refuses
      // the project: say why before a preview starts.
      if (
        !destroyTransitionAtHandle &&
        (wantsRipple || wantsRolling) &&
        refuseSessionEdit(wantsRipple ? 'ripple' : 'roll', useSessionStore.getState().sessionRefusal)
      ) {
        return
      }
      const currentItem = getItemFromStore()
      const allItems = useItemsStore.getState().items
      const transitions = useTransitionsStore.getState().transitions
      const neighborId = wantsRolling
        ? findRollingNeighborId(currentItem, handle, allItems, transitions)
        : null
      if (wantsRolling && !neighborId) {
        toast.warning('Rolling edit needs a neighbor on this edge')
        return
      }
      const trimmedItemIds = resolveTrimItemIds(currentItem, handle, allItems)
      dragGenerationRef.current = beginEditPreviewDrag()
      // The window key listeners mount after the press and miss keys already held.
      altKeyRef.current = e.altKey
      shiftKeyRef.current = e.shiftKey
      magneticSnapTargetsRef.current = getMagneticSnapTargets()
      setDragState({
        isDragging: true,
        draggedItemIds: [currentItem.id],
        offset: { x: 0, y: 0 },
      })
      setActiveSnapTarget(null)

      setTrimState({
        isTrimming: true,
        handle,
        startX: e.clientX,
        initialFrom: item.from,
        initialDuration: item.durationInFrames,
        currentDelta: 0,
        isRollingEdit: wantsRolling,
        isRippleEdit: wantsRipple,
        neighborId,
        forcedMode,
        isConstrained: false,
        constraintLabel: null,
        destroyTransitionAtHandle,
        trimmedItemIds,
      })

      initTrimStartPreviews({
        wantsRolling,
        neighborId,
        itemId: item.id,
        handle,
        destroyTransitionAtHandle,
      })
    },
    [
      item.from,
      item.durationInFrames,
      trackLocked,
      getItemFromStore,
      getMagneticSnapTargets,
      item.id,
      setActiveSnapTarget,
      setDragState,
    ],
  )

  return {
    isTrimming: trimState.isTrimming,
    trimHandle: trimState.handle,
    trimDelta: trimState.currentDelta,
    isRollingEdit: trimState.isRollingEdit,
    isRippleEdit: trimState.isRippleEdit,
    trimConstrained: trimState.isConstrained,
    trimConstraintLabel: trimState.constraintLabel,
    handleTrimStart,
  }
}
