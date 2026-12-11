import { useState, useCallback, useRef, useEffect } from 'react'
import type { Dispatch, SetStateAction } from 'react'
import type { TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { commitPreviewFrameToCurrentFrame } from '@/shared/state/playback'
import { useEditorStore } from '@/shared/state/editor'
import { DRAG_THRESHOLD_PIXELS } from '../constants'
import { useItemsStore } from '../stores/items-store'
import { useTransitionsStore } from '../stores/transitions-store'
import { useSelectionStore } from '@/shared/state/selection'
import { useDragInteractionPreamble } from './use-drag-interaction-preamble'
import type { SnapTarget } from '../types/drag'
import { useSlipEditPreviewStore } from '../stores/slip-edit-preview-store'
import { useSlideEditPreviewStore } from '../stores/slide-edit-preview-store'
import { useLinkedEditPreviewStore } from '../stores/linked-edit-preview-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { slipItem, slideItem } from '../stores/actions/item-actions'
import { beginEditPreviewDrag, clearEditPreviewsAfter } from '../stores/edit-preview-drag'
import { useSessionStore } from '../stores/session-store'
import { refuseSessionEdit } from '../stores/session-refusal'
import {
  getSourceProperties,
  isMediaItem,
  timelineToSourceFrames,
} from '../utils/source-calculations'
import { clampTrimAmount, clampToAdjacentItems } from '../utils/trim-utils'
import { findNearestSnapTargetExcluding } from '../utils/timeline-snap-utils'
import {
  findEditNeighborsWithTransitions,
  findNearestNeighbors,
} from '../utils/transition-linked-neighbors'
import { computeClampedSlipDelta } from '../utils/slip-utils'
import {
  getMatchingSynchronizedLinkedCounterpart,
  getSynchronizedLinkedItems,
} from '../utils/linked-items'
import {
  canAddTransition,
  clampDeltaToLastValidValue,
  clampSlipDeltaToPreserveTransitions,
  clampSlideDeltaToPreserveTransitions,
} from '../utils/transition-utils'
import {
  applyMovePreview,
  applySlidePreview,
  applySlipPreview,
  applyTrimEndPreview,
  applyTrimStartPreview,
  type PreviewItemUpdate,
} from '../utils/item-edit-preview'
import { hasExceededDragThreshold } from '../utils/drag-threshold'
import type { DragInteractionPreamble } from './use-drag-interaction-preamble'
import {
  computeSlideContinuitySourceDelta,
  computeSlideCounterpartSourceDelta,
} from '../utils/slide-utils'
import {
  clampSlideDeltaToPreserveKeyframes,
  type SlideParticipant,
} from '../utils/slide-keyframe-constraints'
import { createRafCoalescedCallback } from '../utils/raf-coalesced-callback'

interface SlipSlideState {
  isActive: boolean
  mode: 'slip' | 'slide' | null
  startX: number
  currentDelta: number
  leftNeighborId: string | null
  rightNeighborId: string | null
  isConstrained: boolean
  constraintEdge: 'start' | 'end' | null
  constraintLabel: string | null
}

interface SlipSlideStartOptions {
  activateOnMoveThreshold?: boolean
}

export interface SlideParticipantConstraintContext {
  participant: TimelineItem
  leftAdjacent: TimelineItem | null
  rightAdjacent: TimelineItem | null
  nearestNeighbors: ReturnType<typeof findNearestNeighbors>
  excludeIds: Set<string>
  leftAdjacentNearestStart: number | null
  rightAdjacentNearestEnd: number | null
}

export interface SlideGestureContext {
  currentItem: TimelineItem
  allItems: TimelineItem[]
  itemsById: Map<string, TimelineItem>
  transitions: Transition[]
  leftNeighbor: TimelineItem | null
  rightNeighbor: TimelineItem | null
  snapTargets: SnapTarget[]
  snapExcludeIds: Set<string>
  linkedSelectionEnabled: boolean
  synchronizedCounterpart: TimelineItem | null
  leftCounterpart: TimelineItem | null
  rightCounterpart: TimelineItem | null
  slideItemIds: Set<string>
  primaryNearestNeighbors: ReturnType<typeof findNearestNeighbors>
  leftNeighborNearestStart: number | null
  rightNeighborNearestEnd: number | null
  participantContexts: SlideParticipantConstraintContext[]
  relatedTransitions: Transition[]
}

/**
 * Computes the exact source-frame slip each slid media member receives for a slide of `delta`
 * timeline frames, matching Rust's `slide_slips` in `editor-core`:
 * - Continuity is checked on the anchor (`currentItem`, `leftNeighbor`, `rightNeighbor`) alone.
 * - The anchor's desired slip is clamped jointly across every slid media member's handle bounds
 *   (anchor + linked counterparts), scaled by each member's source-fps ratio relative to the anchor.
 * - If any member clamps the joint slip to 0 (or reverses its sign), no member slips.
 * - Otherwise every slid media member slips by its scaled share, regardless of its own neighbours.
 */
export function computeJointSlideSlips(
  anchor: TimelineItem,
  leftNeighbor: TimelineItem | null,
  rightNeighbor: TimelineItem | null,
  participants: readonly TimelineItem[],
  delta: number,
  fps: number,
): Map<string, number> {
  const slips = new Map<string, number>()
  const wanted = computeSlideContinuitySourceDelta(anchor, leftNeighbor, rightNeighbor, delta, fps)
  if (wanted === 0) return slips

  let by = Math.trunc(wanted)
  if (by === 0) return slips

  const anchorSourceFps = anchor.sourceFps ?? fps
  const members: TimelineItem[] = [anchor, ...participants]
  const mediaMembers: { item: TimelineItem; ratio: number }[] = []

  for (const member of members) {
    if (!isMediaItem(member)) continue
    const memberSourceFps = member.sourceFps ?? fps
    const ratio = memberSourceFps / anchorSourceFps
    if (!Number.isFinite(ratio) || ratio <= 0) continue

    const source = getSourceProperties(member)
    const memberStart = source.sourceStart
    const memberEnd =
      source.sourceEnd ??
      memberStart + timelineToSourceFrames(member.durationInFrames, source.speed, fps, memberSourceFps)
    const memberDuration = source.sourceDuration

    const lo = -Math.floor(memberStart / ratio)
    by = Math.max(by, Math.min(lo, 0))

    if (memberDuration !== undefined) {
      const hi = Math.floor((memberDuration - memberEnd) / ratio)
      by = Math.min(by, Math.max(hi, 0))
    }

    mediaMembers.push({ item: member, ratio })
  }

  if (by === 0 || (by > 0) !== (wanted > 0)) return slips

  for (const { item, ratio } of mediaMembers) {
    const memberSlip = by * ratio
    if (memberSlip !== 0) {
      slips.set(item.id, memberSlip)
    }
  }
  return slips
}

function applySourceSlipPreview(item: TimelineItem, sourceDelta: number): TimelineItem {
  if (
    sourceDelta === 0 ||
    (item.type !== 'video' && item.type !== 'audio' && item.type !== 'composition')
  ) {
    return item
  }
  return {
    ...item,
    sourceStart: (item.sourceStart ?? 0) + sourceDelta,
    ...(item.sourceEnd !== undefined ? { sourceEnd: item.sourceEnd + sourceDelta } : {}),
  }
}

/**
 * Clamps a slide delta so every transition attached to the anchor, its linked slide participants,
 * or any of their trimmed neighbours remains valid under the exact joint continuity slips that
 * Rust `slideTrim` / `slide_preview_bounds` commits.
 */
export function clampSlideDeltaToPreserveTransitionsWithContextImpl(
  requestedDelta: number,
  context: Pick<
    SlideGestureContext,
    | 'currentItem'
    | 'leftNeighbor'
    | 'rightNeighbor'
    | 'participantContexts'
    | 'relatedTransitions'
    | 'itemsById'
  >,
  fps: number,
): number {
  if (requestedDelta === 0 || context.relatedTransitions.length === 0) {
    return requestedDelta
  }

  const participants = context.participantContexts.map((pc) => pc.participant)

  const isValid = (delta: number): boolean => {
    const previewById = new Map<string, TimelineItem>()
    const jointSlips = computeJointSlideSlips(
      context.currentItem,
      context.leftNeighbor,
      context.rightNeighbor,
      participants,
      delta,
      fps,
    )

    if (context.leftNeighbor) {
      previewById.set(
        context.leftNeighbor.id,
        applyPreviewUpdate(
          context.leftNeighbor,
          applyTrimEndPreview(context.leftNeighbor, delta, fps),
        ),
      )
    }

    if (context.rightNeighbor) {
      previewById.set(
        context.rightNeighbor.id,
        applyPreviewUpdate(
          context.rightNeighbor,
          applyTrimStartPreview(context.rightNeighbor, delta, fps),
        ),
      )
    }

    for (const participantContext of context.participantContexts) {
      const { participant, leftAdjacent, rightAdjacent } = participantContext
      const movedParticipant = applyPreviewUpdate(participant, applyMovePreview(participant, delta))
      const participantSlip = jointSlips.get(participant.id) ?? 0
      previewById.set(participant.id, applySourceSlipPreview(movedParticipant, participantSlip))
      if (leftAdjacent) {
        previewById.set(
          leftAdjacent.id,
          applyPreviewUpdate(leftAdjacent, applyTrimEndPreview(leftAdjacent, delta, fps)),
        )
      }
      if (rightAdjacent) {
        previewById.set(
          rightAdjacent.id,
          applyPreviewUpdate(rightAdjacent, applyTrimStartPreview(rightAdjacent, delta, fps)),
        )
      }
    }

    const movedAnchor = applyPreviewUpdate(
      context.currentItem,
      applyMovePreview(context.currentItem, delta),
    )
    const anchorSlip = jointSlips.get(context.currentItem.id) ?? 0
    previewById.set(context.currentItem.id, applySourceSlipPreview(movedAnchor, anchorSlip))

    return context.relatedTransitions.every((transition) => {
      const leftClip =
        previewById.get(transition.leftClipId) ??
        context.itemsById.get(transition.leftClipId) ??
        null
      const rightClip =
        previewById.get(transition.rightClipId) ??
        context.itemsById.get(transition.rightClipId) ??
        null
      if (!leftClip || !rightClip) return true
      return canAddTransition(
        leftClip,
        rightClip,
        transition.durationInFrames,
        transition.alignment,
        fps,
      ).canAdd
    })
  }

  return clampDeltaToLastValidValue(requestedDelta, isValid)
}

function findAdjacentTrackNeighbors(
  item: TimelineItem,
  items: TimelineItem[],
): { leftAdjacent: TimelineItem | null; rightAdjacent: TimelineItem | null } {
  const itemEnd = item.from + item.durationInFrames
  let leftAdjacent: TimelineItem | null = null
  let rightAdjacent: TimelineItem | null = null

  for (const other of items) {
    if (other.id === item.id || other.trackId !== item.trackId) continue
    const otherEnd = other.from + other.durationInFrames

    if (otherEnd === item.from && (!leftAdjacent || other.from > leftAdjacent.from)) {
      leftAdjacent = other
    }
    if (other.from === itemEnd && (!rightAdjacent || other.from < rightAdjacent.from)) {
      rightAdjacent = other
    }
  }

  return { leftAdjacent, rightAdjacent }
}

function findNearestStartAtOrAfter(
  item: TimelineItem,
  items: TimelineItem[],
  excludeIds: ReadonlySet<string>,
): number | null {
  const itemEnd = item.from + item.durationInFrames
  let nearestStart = Infinity

  for (const other of items) {
    if (other.id === item.id || other.trackId !== item.trackId || excludeIds.has(other.id)) continue
    if (other.from >= itemEnd) {
      nearestStart = Math.min(nearestStart, other.from)
    }
  }

  return Number.isFinite(nearestStart) ? nearestStart : null
}

function findNearestEndAtOrBefore(
  item: TimelineItem,
  items: TimelineItem[],
  excludeIds: ReadonlySet<string>,
): number | null {
  let nearestEnd = -Infinity

  for (const other of items) {
    if (other.id === item.id || other.trackId !== item.trackId || excludeIds.has(other.id)) continue
    const otherEnd = other.from + other.durationInFrames
    if (otherEnd <= item.from) {
      nearestEnd = Math.max(nearestEnd, otherEnd)
    }
  }

  return Number.isFinite(nearestEnd) ? nearestEnd : null
}

function clampEndAgainstNearestStart(
  item: TimelineItem,
  trimAmount: number,
  nearestStart: number | null,
): number {
  if (trimAmount <= 0 || nearestStart === null) return trimAmount
  const itemEnd = item.from + item.durationInFrames
  const maxExtend = nearestStart - itemEnd
  return trimAmount > maxExtend ? maxExtend : trimAmount
}

function clampStartAgainstNearestEnd(
  item: TimelineItem,
  trimAmount: number,
  nearestEnd: number | null,
): number {
  if (trimAmount >= 0 || nearestEnd === null) return trimAmount
  const maxExtend = item.from - nearestEnd
  if (-trimAmount > maxExtend) {
    return maxExtend > 0 ? -maxExtend : 0
  }
  return trimAmount
}

function applyPreviewUpdate(
  item: TimelineItem,
  previewUpdate: PreviewItemUpdate | null | undefined,
): TimelineItem {
  return previewUpdate ? ({ ...item, ...previewUpdate } as TimelineItem) : item
}

interface SlipSlideClampResult {
  clamped: number
  isConstrained: boolean
  constraintEdge: 'start' | 'end' | null
  constraintLabel: string | null
}

interface SlipSlideLocalRefs {
  latestDeltaRef: { current: number }
  stateRef: { current: SlipSlideState }
  setState: Dispatch<SetStateAction<SlipSlideState>>
}

function resolveSlipDelta(options: {
  currentItem: TimelineItem
  deltaFrames: number
  fps: number
  clampSlipDelta: (delta: number) => number
  allItems: TimelineItem[]
  transitions: Transition[]
  linkedSelectionEnabled: boolean
}): SlipSlideClampResult {
  const { currentItem, deltaFrames, fps, clampSlipDelta, allItems, transitions } = options
  const { speed, sourceFps } = getSourceProperties(currentItem)
  const effectiveSourceFps = sourceFps ?? fps
  const sourceFramesDelta = -timelineToSourceFrames(deltaFrames, speed, fps, effectiveSourceFps)

  const sourceClamped = clampSlipDelta(sourceFramesDelta)
  const synchronizedItems = options.linkedSelectionEnabled
    ? getSynchronizedLinkedItems(allItems, currentItem.id)
    : [currentItem]
  let transitionClamped = sourceClamped
  for (const synchronizedItem of synchronizedItems) {
    const source = getSourceProperties(synchronizedItem)
    transitionClamped = computeClampedSlipDelta(
      source.sourceStart,
      source.sourceEnd,
      source.sourceDuration,
      transitionClamped,
    )
    transitionClamped = clampSlipDeltaToPreserveTransitions(
      synchronizedItem,
      transitionClamped,
      allItems,
      transitions,
      fps,
    )
  }
  const clamped = transitionClamped
  const isConstrained = clamped !== sourceFramesDelta
  return {
    clamped,
    isConstrained,
    constraintEdge: !isConstrained ? null : sourceFramesDelta > clamped ? 'end' : 'start',
    constraintLabel:
      clamped !== sourceClamped
        ? 'transition limit'
        : sourceClamped !== sourceFramesDelta
          ? 'no handle'
          : null,
  }
}

function syncSlipPreview(options: { itemId: string; trackId: string; clamped: number }): void {
  const { itemId, trackId, clamped } = options
  const previewStore = useSlipEditPreviewStore.getState()
  if (previewStore.itemId !== itemId || previewStore.trackId !== trackId) {
    previewStore.setPreview({
      itemId,
      trackId,
      slipDelta: clamped,
    })
  } else if (previewStore.slipDelta !== clamped) {
    previewStore.setSlipDelta(clamped)
  }
}

function commitDragLocalState(refs: SlipSlideLocalRefs, result: SlipSlideClampResult): void {
  const { latestDeltaRef, stateRef, setState } = refs
  const { clamped, isConstrained, constraintEdge, constraintLabel } = result
  const deltaChanged = clamped !== latestDeltaRef.current
  const constraintChanged =
    isConstrained !== stateRef.current.isConstrained ||
    constraintEdge !== stateRef.current.constraintEdge ||
    constraintLabel !== stateRef.current.constraintLabel
  if (!deltaChanged && !constraintChanged) {
    return
  }
  latestDeltaRef.current = clamped
  if (constraintChanged) {
    setState((prev) => ({
      ...prev,
      currentDelta: clamped,
      isConstrained,
      constraintEdge,
      constraintLabel,
    }))
  }
}

function buildSlipLinkedUpdates(options: {
  linkedSelectionEnabled: boolean
  allItems: TimelineItem[]
  currentItem: TimelineItem
  clamped: number
}): PreviewItemUpdate[] {
  const { linkedSelectionEnabled, allItems, currentItem, clamped } = options
  if (!linkedSelectionEnabled) return []
  return getSynchronizedLinkedItems(allItems, currentItem.id)
    .filter((linkedItem) => linkedItem.id !== currentItem.id)
    .map((linkedItem) => applySlipPreview(linkedItem, clamped))
}

function snapSlideDelta(options: {
  slideContext: SlideGestureContext | null
  storeItem: TimelineItem
  itemId: string
  leftNeighborId: string | null
  rightNeighborId: string | null
  deltaFrames: number
  isSnapEnabled: DragInteractionPreamble['isSnapEnabled']
  getMagneticSnapTargets: DragInteractionPreamble['getMagneticSnapTargets']
  getSnapThresholdFrames: DragInteractionPreamble['getSnapThresholdFrames']
}): number {
  const {
    slideContext,
    storeItem,
    itemId,
    leftNeighborId,
    rightNeighborId,
    isSnapEnabled,
    getMagneticSnapTargets,
    getSnapThresholdFrames,
  } = options
  let { deltaFrames } = options
  if (!isSnapEnabled()) return deltaFrames
  const targets = slideContext?.snapTargets ?? getMagneticSnapTargets()
  const excludeIds =
    slideContext?.snapExcludeIds ??
    new Set<string>([itemId, leftNeighborId ?? '', rightNeighborId ?? ''].filter(Boolean))

  const newStart = storeItem.from + deltaFrames
  const newEnd = newStart + storeItem.durationInFrames

  let bestSnap: { frame: number; offset: number } | null = null

  const snapThreshold = getSnapThresholdFrames()

  const startTarget = findNearestSnapTargetExcluding(newStart, targets, snapThreshold, excludeIds)
  if (startTarget) {
    bestSnap = { frame: startTarget.frame, offset: startTarget.frame - newStart }
  }

  const endTarget = findNearestSnapTargetExcluding(newEnd, targets, snapThreshold, excludeIds)
  if (endTarget && (!bestSnap || Math.abs(endTarget.frame - newEnd) < Math.abs(bestSnap.offset))) {
    bestSnap = { frame: endTarget.frame, offset: endTarget.frame - newEnd }
  }

  if (bestSnap) {
    deltaFrames += bestSnap.offset
  }
  return deltaFrames
}

type SlideKeyframeCheck = SlideParticipant

function buildSlideKeyframeChecks(options: {
  slideContext: SlideGestureContext | null
  storeItem: TimelineItem
  leftNeighborId: string | null
  rightNeighborId: string | null
  allItems: TimelineItem[]
}): SlideKeyframeCheck[] {
  const { slideContext, storeItem, leftNeighborId, rightNeighborId, allItems } = options
  if (slideContext) {
    return [
      {
        item: slideContext.currentItem,
        leftNeighbor: slideContext.leftNeighbor,
        rightNeighbor: slideContext.rightNeighbor,
      },
      ...slideContext.participantContexts.map((participantContext) => ({
        item: participantContext.participant,
        leftNeighbor: participantContext.leftAdjacent,
        rightNeighbor: participantContext.rightAdjacent,
      })),
    ]
  }
  return [
    {
      item: storeItem,
      leftNeighbor: leftNeighborId
        ? (allItems.find((candidate) => candidate.id === leftNeighborId) ?? null)
        : null,
      rightNeighbor: rightNeighborId
        ? (allItems.find((candidate) => candidate.id === rightNeighborId) ?? null)
        : null,
    },
  ]
}

function resolveSlideClamp(options: {
  slideContext: SlideGestureContext | null
  storeItem: TimelineItem
  deltaFrames: number
  leftNeighborId: string | null
  rightNeighborId: string | null
  allItems: TimelineItem[]
  transitions: Transition[]
  keyframesByItemId: ReturnType<typeof useKeyframesStore.getState>['keyframesByItemId']
  fps: number
  clampSlideDelta: (
    delta: number,
    leftNeighborId: string | null,
    rightNeighborId: string | null,
  ) => number
  clampSlideDeltaWithContext: (delta: number, context: SlideGestureContext) => number
  clampSlideDeltaToPreserveTransitionsWithContext: (
    requestedDelta: number,
    context: SlideGestureContext,
  ) => number
}): SlipSlideClampResult {
  const {
    slideContext,
    storeItem,
    leftNeighborId,
    rightNeighborId,
    allItems,
    transitions,
    keyframesByItemId,
    fps,
    clampSlideDelta,
    clampSlideDeltaWithContext,
    clampSlideDeltaToPreserveTransitionsWithContext,
  } = options
  let { deltaFrames } = options
  const sourceClamped = slideContext
    ? clampSlideDeltaWithContext(deltaFrames, slideContext)
    : clampSlideDelta(deltaFrames, leftNeighborId, rightNeighborId)
  let transitionClamped = slideContext
    ? clampSlideDeltaToPreserveTransitionsWithContext(sourceClamped, slideContext)
    : clampSlideDeltaToPreserveTransitions(
        storeItem,
        sourceClamped,
        leftNeighborId
          ? (allItems.find((candidate) => candidate.id === leftNeighborId) ?? null)
          : null,
        rightNeighborId
          ? (allItems.find((candidate) => candidate.id === rightNeighborId) ?? null)
          : null,
        allItems,
        transitions,
        fps,
      )
  transitionClamped = clampSlideDeltaToPreserveKeyframes(
    transitionClamped,
    buildSlideKeyframeChecks({
      slideContext,
      storeItem,
      leftNeighborId,
      rightNeighborId,
      allItems,
    }),
    slideContext?.transitions ?? transitions,
    keyframesByItemId,
  )
  const clamped = transitionClamped
  const isConstrained = clamped !== deltaFrames
  return {
    clamped,
    isConstrained,
    constraintEdge: !isConstrained ? null : deltaFrames > clamped ? 'end' : 'start',
    constraintLabel: resolveSlideConstraintLabel({
      isConstrained,
      sourceClamped,
      deltaFrames,
      storeItem,
    }),
  }
}

function resolveSlideConstraintLabel(options: {
  isConstrained: boolean
  sourceClamped: number
  deltaFrames: number
  storeItem: TimelineItem
}): string | null {
  const { isConstrained, sourceClamped, deltaFrames, storeItem } = options
  if (!isConstrained) return null
  if (sourceClamped === deltaFrames) return 'transition limit'
  return storeItem.from + deltaFrames < 0 ? 'timeline start' : 'neighbor limit'
}

function syncSlidePreview(options: {
  itemId: string
  storeItem: TimelineItem
  leftNeighborId: string | null
  rightNeighborId: string | null
  clamped: number
}): void {
  const { itemId, storeItem, leftNeighborId, rightNeighborId, clamped } = options
  const previewStore = useSlideEditPreviewStore.getState()
  if (
    previewStore.itemId !== itemId ||
    previewStore.trackId !== storeItem.trackId ||
    previewStore.leftNeighborId !== leftNeighborId ||
    previewStore.rightNeighborId !== rightNeighborId
  ) {
    previewStore.setPreview({
      itemId,
      trackId: storeItem.trackId,
      leftNeighborId,
      rightNeighborId,
      slideDelta: clamped,
    })
  } else if (previewStore.slideDelta !== clamped) {
    previewStore.setSlideDelta(clamped)
  }
}

interface ResolvedSlideCounterparts {
  counterpart: TimelineItem
  left: TimelineItem | null
  right: TimelineItem | null
}

function resolveSlideCounterparts(options: {
  slideContext: SlideGestureContext | null
  linkedSelectionEnabled: boolean
  allItems: TimelineItem[]
  storeItem: TimelineItem
  leftNeighborId: string | null
  rightNeighborId: string | null
}): ResolvedSlideCounterparts | null {
  const {
    slideContext,
    linkedSelectionEnabled,
    allItems,
    storeItem,
    leftNeighborId,
    rightNeighborId,
  } = options
  const synchronizedCounterpart = slideContext
    ? slideContext.synchronizedCounterpart
    : linkedSelectionEnabled
      ? (getSynchronizedLinkedItems(allItems, storeItem.id).find(
          (candidate) => candidate.id !== storeItem.id,
        ) ?? null)
      : null
  if (!synchronizedCounterpart) return null

  const counterpartContext = slideContext?.participantContexts.find(
    ({ participant }) => participant.id === synchronizedCounterpart.id,
  )
  const leftCounterpart = resolveCounterpartNeighbor(counterpartContext, slideContext, {
    neighborId: leftNeighborId,
    allItems,
    trackId: synchronizedCounterpart.trackId,
    itemType: synchronizedCounterpart.type,
    side: 'left',
  })
  const rightCounterpart = resolveCounterpartNeighbor(counterpartContext, slideContext, {
    neighborId: rightNeighborId,
    allItems,
    trackId: synchronizedCounterpart.trackId,
    itemType: synchronizedCounterpart.type,
    side: 'right',
  })
  return { counterpart: synchronizedCounterpart, left: leftCounterpart, right: rightCounterpart }
}

function resolveCounterpartNeighbor(
  counterpartContext:
    | { leftAdjacent: TimelineItem | null; rightAdjacent: TimelineItem | null }
    | undefined,
  slideContext: SlideGestureContext | null,
  options: {
    neighborId: string | null
    allItems: TimelineItem[]
    trackId: string
    itemType: TimelineItem['type']
    side: 'left' | 'right'
  },
): TimelineItem | null {
  const { neighborId, allItems, trackId, itemType, side } = options
  if (counterpartContext) {
    return side === 'left' ? counterpartContext.leftAdjacent : counterpartContext.rightAdjacent
  }
  if (slideContext) {
    return side === 'left' ? slideContext.leftCounterpart : slideContext.rightCounterpart
  }
  if (!neighborId) return null
  return getMatchingSynchronizedLinkedCounterpart(allItems, neighborId, trackId, itemType)
}

function buildSlideLinkedUpdates(options: {
  counterparts: ResolvedSlideCounterparts | null
  clamped: number
  /** The slid clip and the source frames it slips by, which the commit slips the counterpart by. */
  slidItem: TimelineItem
  slidItemSourceDelta: number
  fps: number
}): PreviewItemUpdate[] {
  const { counterparts, clamped, slidItem, slidItemSourceDelta, fps } = options
  if (!counterparts) return []
  const { counterpart, left, right } = counterparts
  const sourceDelta = computeSlideCounterpartSourceDelta(
    slidItem,
    counterpart,
    slidItemSourceDelta,
    fps,
  )
  const linkedPreviewUpdates: PreviewItemUpdate[] = [
    applySlidePreview(counterpart, clamped, sourceDelta),
  ]

  if (left) {
    linkedPreviewUpdates.push(applyTrimEndPreview(left, clamped, fps))
  }
  if (right) {
    linkedPreviewUpdates.push(applyTrimStartPreview(right, clamped, fps))
  }
  return linkedPreviewUpdates
}

export function useTimelineSlipSlide(
  item: TimelineItem,
  timelineDuration: number,
  trackLocked: boolean = false,
) {
  const {
    pixelsToTime,
    fps,
    setDragState,
    getMagneticSnapTargets,
    getSnapThresholdFrames,
    isSnapEnabled,
  } = useDragInteractionPreamble(item, timelineDuration)

  const [state, setState] = useState<SlipSlideState>({
    isActive: false,
    mode: null,
    startX: 0,
    currentDelta: 0,
    leftNeighborId: null,
    rightNeighborId: null,
    isConstrained: false,
    constraintEdge: null,
    constraintLabel: null,
  })

  const stateRef = useRef(state)
  stateRef.current = state
  const latestDeltaRef = useRef(0)
  /** Generation of this hook's latest drag (`beginEditPreviewDrag`). */
  const dragGenerationRef = useRef(0)
  const pendingStartCleanupRef = useRef<(() => void) | null>(null)
  const slideGestureContextRef = useRef<SlideGestureContext | null>(null)

  const getItemFromStore = useCallback(() => {
    return useItemsStore.getState().items.find((i) => i.id === item.id) ?? item
  }, [item])
  const clampSlideDeltaRef = useRef<
    (delta: number, leftNeighborId: string | null, rightNeighborId: string | null) => number
  >((_delta: number, _leftNeighborId: string | null, _rightNeighborId: string | null) => 0)

  const findNeighbors = useCallback(() => {
    const allItems = useItemsStore.getState().items
    const currentItem = getItemFromStore()
    const transitions = useTransitionsStore.getState().transitions
    return findEditNeighborsWithTransitions(currentItem, allItems, transitions)
  }, [getItemFromStore])

  const buildSlideGestureContext = useCallback(
    (
      currentItem: TimelineItem,
      leftNeighbor: TimelineItem | null,
      rightNeighbor: TimelineItem | null,
    ): SlideGestureContext => {
      const allItems = useItemsStore.getState().items
      const transitions = useTransitionsStore.getState().transitions
      const itemsById = new Map(allItems.map((candidate) => [candidate.id, candidate]))
      const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
      const synchronizedItems = linkedSelectionEnabled
        ? getSynchronizedLinkedItems(allItems, currentItem.id)
        : [currentItem]
      const synchronizedCounterpart =
        synchronizedItems.find((candidate) => candidate.id !== currentItem.id) ?? null
      const leftCounterpart =
        leftNeighbor && synchronizedCounterpart
          ? getMatchingSynchronizedLinkedCounterpart(
              allItems,
              leftNeighbor.id,
              synchronizedCounterpart.trackId,
              synchronizedCounterpart.type,
            )
          : null
      const rightCounterpart =
        rightNeighbor && synchronizedCounterpart
          ? getMatchingSynchronizedLinkedCounterpart(
              allItems,
              rightNeighbor.id,
              synchronizedCounterpart.trackId,
              synchronizedCounterpart.type,
            )
          : null
      const slideItemIds = new Set<string>(
        [currentItem.id, leftNeighbor?.id ?? '', rightNeighbor?.id ?? ''].filter(Boolean),
      )
      const snapExcludeIds = new Set<string>(slideItemIds)
      const snapTargets = getMagneticSnapTargets()
      const primaryNearestNeighbors = findNearestNeighbors(currentItem, allItems)
      const leftNeighborNearestStart = leftNeighbor
        ? findNearestStartAtOrAfter(leftNeighbor, allItems, slideItemIds)
        : null
      const rightNeighborNearestEnd = rightNeighbor
        ? findNearestEndAtOrBefore(rightNeighbor, allItems, slideItemIds)
        : null

      const participantContexts: SlideParticipantConstraintContext[] = synchronizedItems
        .filter((candidate) => candidate.id !== currentItem.id)
        .map((participant) => {
          const excludeIds = new Set<string>(slideItemIds)
          for (const synchronizedItem of synchronizedItems) {
            excludeIds.add(synchronizedItem.id)
          }

          const { leftAdjacent, rightAdjacent } = findAdjacentTrackNeighbors(participant, allItems)
          if (leftAdjacent) excludeIds.add(leftAdjacent.id)
          if (rightAdjacent) excludeIds.add(rightAdjacent.id)

          return {
            participant,
            leftAdjacent,
            rightAdjacent,
            nearestNeighbors: findNearestNeighbors(participant, allItems),
            excludeIds,
            leftAdjacentNearestStart: leftAdjacent
              ? findNearestStartAtOrAfter(leftAdjacent, allItems, excludeIds)
              : null,
            rightAdjacentNearestEnd: rightAdjacent
              ? findNearestEndAtOrBefore(rightAdjacent, allItems, excludeIds)
              : null,
          }
        })

      const affectedIds = new Set<string>([currentItem.id])
      if (leftNeighbor) affectedIds.add(leftNeighbor.id)
      if (rightNeighbor) affectedIds.add(rightNeighbor.id)
      for (const participantContext of participantContexts) {
        affectedIds.add(participantContext.participant.id)
        if (participantContext.leftAdjacent) affectedIds.add(participantContext.leftAdjacent.id)
        if (participantContext.rightAdjacent) affectedIds.add(participantContext.rightAdjacent.id)
      }
      const relatedTransitions = transitions.filter(
        (transition) =>
          affectedIds.has(transition.leftClipId) || affectedIds.has(transition.rightClipId),
      )

      return {
        currentItem,
        allItems,
        itemsById,
        transitions,
        leftNeighbor,
        rightNeighbor,
        snapTargets,
        snapExcludeIds,
        linkedSelectionEnabled,
        synchronizedCounterpart,
        leftCounterpart,
        rightCounterpart,
        slideItemIds,
        primaryNearestNeighbors,
        leftNeighborNearestStart,
        rightNeighborNearestEnd,
        participantContexts,
        relatedTransitions,
      }
    },
    [getMagneticSnapTargets],
  )

  const beginSlipSlideGesture = useCallback(
    (startX: number, mode: 'slip' | 'slide') => {
      // The session applies slip and slide; while the engine refuses the project, say why before
      // a preview starts.
      if (refuseSessionEdit(mode, useSessionStore.getState().sessionRefusal)) return
      commitPreviewFrameToCurrentFrame()
      dragGenerationRef.current = beginEditPreviewDrag()

      const { leftNeighbor, rightNeighbor } = findNeighbors()
      const currentItem = getItemFromStore()

      setDragState({
        isDragging: true,
        draggedItemIds: [item.id],
        offset: { x: 0, y: 0 },
      })

      setState({
        isActive: true,
        mode,
        startX,
        currentDelta: 0,
        leftNeighborId: leftNeighbor?.id ?? null,
        rightNeighborId: rightNeighbor?.id ?? null,
        isConstrained: false,
        constraintEdge: null,
        constraintLabel: null,
      })
      latestDeltaRef.current = 0

      if (mode === 'slip') {
        useSlipEditPreviewStore.getState().setPreview({
          itemId: item.id,
          trackId: currentItem.trackId,
          slipDelta: 0,
        })
        slideGestureContextRef.current = null
      } else {
        const slideContext = buildSlideGestureContext(
          currentItem,
          leftNeighbor ?? null,
          rightNeighbor ?? null,
        )
        slideGestureContextRef.current = slideContext
        const keyframesByItemId = useKeyframesStore.getState().keyframesByItemId
        const keyframeChecks = buildSlideKeyframeChecks({
          slideContext,
          storeItem: currentItem,
          leftNeighborId: leftNeighbor?.id ?? null,
          rightNeighborId: rightNeighbor?.id ?? null,
          allItems: slideContext.allItems,
        })
        const sourceMinDelta = clampSlideDeltaRef.current(
          -1_000_000_000,
          leftNeighbor?.id ?? null,
          rightNeighbor?.id ?? null,
        )
        const sourceMaxDelta = clampSlideDeltaRef.current(
          1_000_000_000,
          leftNeighbor?.id ?? null,
          rightNeighbor?.id ?? null,
        )
        const slideMinDelta = clampSlideDeltaToPreserveKeyframes(
          clampSlideDeltaToPreserveTransitionsWithContextImpl(sourceMinDelta, slideContext, fps),
          keyframeChecks,
          slideContext.transitions,
          keyframesByItemId,
        )
        const slideMaxDelta = clampSlideDeltaToPreserveKeyframes(
          clampSlideDeltaToPreserveTransitionsWithContextImpl(sourceMaxDelta, slideContext, fps),
          keyframeChecks,
          slideContext.transitions,
          keyframesByItemId,
        )
        useSlideEditPreviewStore.getState().setPreview({
          itemId: item.id,
          trackId: currentItem.trackId,
          leftNeighborId: leftNeighbor?.id ?? null,
          rightNeighborId: rightNeighbor?.id ?? null,
          slideDelta: 0,
          minDelta: slideMinDelta,
          maxDelta: slideMaxDelta,
        })
      }

      const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
      if (linkedSelectionEnabled) {
        const allItems = useItemsStore.getState().items
        const companions = getSynchronizedLinkedItems(allItems, currentItem.id).filter(
          (c) => c.id !== currentItem.id,
        )
        if (companions.length > 0) {
          const updates: PreviewItemUpdate[] = companions.map((c) =>
            mode === 'slip' ? applySlipPreview(c, 0) : applyMovePreview(c, 0),
          )
          useLinkedEditPreviewStore.getState().setUpdates(updates)
        }
      }
    },
    [buildSlideGestureContext, findNeighbors, fps, getItemFromStore, item.id, setDragState],
  )

  const clampSlipDelta = useCallback(
    (delta: number): number => {
      const currentItem = getItemFromStore()
      if (!isMediaItem(currentItem)) return 0

      const { sourceStart, sourceEnd, sourceDuration } = getSourceProperties(currentItem)
      return computeClampedSlipDelta(sourceStart, sourceEnd, sourceDuration, delta)
    },
    [getItemFromStore],
  )

  const clampSlideDelta = useCallback(
    (delta: number, leftNeighborId: string | null, rightNeighborId: string | null): number => {
      const currentItem = getItemFromStore()
      let clamped = delta

      if (currentItem.from + clamped < 0) {
        clamped = -currentItem.from
      }

      const allItems = useItemsStore.getState().items
      const slideItemIds = new Set(
        [item.id, leftNeighborId, rightNeighborId].filter(Boolean) as string[],
      )

      if (leftNeighborId) {
        const leftNeighbor = allItems.find((i) => i.id === leftNeighborId)
        if (leftNeighbor) {
          const { clampedAmount } = clampTrimAmount(leftNeighbor, 'end', clamped, fps)
          if (Math.abs(clampedAmount) < Math.abs(clamped)) {
            clamped = clampedAmount
          }
          const adjacentClamped = clampToAdjacentItems(
            leftNeighbor,
            'end',
            clamped,
            allItems,
            slideItemIds,
          )
          if (Math.abs(adjacentClamped) < Math.abs(clamped)) {
            clamped = adjacentClamped
          }
        }
      }

      if (rightNeighborId) {
        const rightNeighbor = allItems.find((i) => i.id === rightNeighborId)
        if (rightNeighbor) {
          const { clampedAmount } = clampTrimAmount(rightNeighbor, 'start', clamped, fps)
          if (Math.abs(clampedAmount) < Math.abs(clamped)) {
            clamped = clampedAmount
          }
          const adjacentClamped = clampToAdjacentItems(
            rightNeighbor,
            'start',
            clamped,
            allItems,
            slideItemIds,
          )
          if (Math.abs(adjacentClamped) < Math.abs(clamped)) {
            clamped = adjacentClamped
          }
        }
      }

      const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
      const participants = linkedSelectionEnabled
        ? getSynchronizedLinkedItems(allItems, currentItem.id)
        : [currentItem]

      for (const participant of participants) {
        if (participant.id === currentItem.id) continue

        const pEnd = participant.from + participant.durationInFrames
        const participantExcludeIds = new Set<string>(slideItemIds)
        for (const p of participants) participantExcludeIds.add(p.id)

        for (const other of allItems) {
          if (other.trackId !== participant.trackId || other.id === participant.id) continue
          const otherEnd = other.from + other.durationInFrames
          if (otherEnd === participant.from) {
            participantExcludeIds.add(other.id)
            const { clampedAmount } = clampTrimAmount(other, 'end', clamped, fps)
            if (Math.abs(clampedAmount) < Math.abs(clamped)) clamped = clampedAmount
          }
          if (other.from === pEnd) {
            participantExcludeIds.add(other.id)
            const { clampedAmount } = clampTrimAmount(other, 'start', clamped, fps)
            if (Math.abs(clampedAmount) < Math.abs(clamped)) clamped = clampedAmount
          }
        }

        const nearest = findNearestNeighbors(participant, allItems)
        if (nearest.leftNeighbor && !participantExcludeIds.has(nearest.leftNeighbor.id)) {
          const wallRight = nearest.leftNeighbor.from + nearest.leftNeighbor.durationInFrames
          const maxLeft = -(participant.from - wallRight)
          if (clamped < maxLeft) clamped = maxLeft
        }
        if (nearest.rightNeighbor && !participantExcludeIds.has(nearest.rightNeighbor.id)) {
          const wallLeft = nearest.rightNeighbor.from
          const maxRight = wallLeft - pEnd
          if (clamped > maxRight) clamped = maxRight
        }
      }

      {
        const primaryEnd = currentItem.from + currentItem.durationInFrames
        const nearest = findNearestNeighbors(currentItem, allItems)
        if (nearest.leftNeighbor && !slideItemIds.has(nearest.leftNeighbor.id)) {
          const wallRight = nearest.leftNeighbor.from + nearest.leftNeighbor.durationInFrames
          const maxLeft = -(currentItem.from - wallRight)
          if (clamped < maxLeft) clamped = maxLeft
        }
        if (nearest.rightNeighbor && !slideItemIds.has(nearest.rightNeighbor.id)) {
          const wallLeft = nearest.rightNeighbor.from
          const maxRight = wallLeft - primaryEnd
          if (clamped > maxRight) clamped = maxRight
        }
      }

      return clamped
    },
    [getItemFromStore, fps, item.id],
  )
  clampSlideDeltaRef.current = clampSlideDelta

  const clampSlideDeltaWithContext = useCallback(
    (delta: number, context: SlideGestureContext): number => {
      let clamped = delta
      const { currentItem } = context

      if (currentItem.from + clamped < 0) {
        clamped = -currentItem.from
      }

      if (context.leftNeighbor) {
        const { clampedAmount } = clampTrimAmount(context.leftNeighbor, 'end', clamped, fps)
        if (Math.abs(clampedAmount) < Math.abs(clamped)) {
          clamped = clampedAmount
        }
        clamped = clampEndAgainstNearestStart(
          context.leftNeighbor,
          clamped,
          context.leftNeighborNearestStart,
        )
      }

      if (context.rightNeighbor) {
        const { clampedAmount } = clampTrimAmount(context.rightNeighbor, 'start', clamped, fps)
        if (Math.abs(clampedAmount) < Math.abs(clamped)) {
          clamped = clampedAmount
        }
        clamped = clampStartAgainstNearestEnd(
          context.rightNeighbor,
          clamped,
          context.rightNeighborNearestEnd,
        )
      }

      for (const participantContext of context.participantContexts) {
        if (participantContext.leftAdjacent) {
          const { clampedAmount } = clampTrimAmount(
            participantContext.leftAdjacent,
            'end',
            clamped,
            fps,
          )
          if (Math.abs(clampedAmount) < Math.abs(clamped)) {
            clamped = clampedAmount
          }
          clamped = clampEndAgainstNearestStart(
            participantContext.leftAdjacent,
            clamped,
            participantContext.leftAdjacentNearestStart,
          )
        }

        if (participantContext.rightAdjacent) {
          const { clampedAmount } = clampTrimAmount(
            participantContext.rightAdjacent,
            'start',
            clamped,
            fps,
          )
          if (Math.abs(clampedAmount) < Math.abs(clamped)) {
            clamped = clampedAmount
          }
          clamped = clampStartAgainstNearestEnd(
            participantContext.rightAdjacent,
            clamped,
            participantContext.rightAdjacentNearestEnd,
          )
        }

        const leftWall = participantContext.nearestNeighbors.leftNeighbor
        if (leftWall && !participantContext.excludeIds.has(leftWall.id)) {
          const wallRight = leftWall.from + leftWall.durationInFrames
          const maxLeft = -(participantContext.participant.from - wallRight)
          if (clamped < maxLeft) clamped = maxLeft
        }

        const rightWall = participantContext.nearestNeighbors.rightNeighbor
        if (rightWall && !participantContext.excludeIds.has(rightWall.id)) {
          const participantEnd =
            participantContext.participant.from + participantContext.participant.durationInFrames
          const maxRight = rightWall.from - participantEnd
          if (clamped > maxRight) clamped = maxRight
        }
      }

      const primaryLeftWall = context.primaryNearestNeighbors.leftNeighbor
      if (primaryLeftWall && !context.slideItemIds.has(primaryLeftWall.id)) {
        const wallRight = primaryLeftWall.from + primaryLeftWall.durationInFrames
        const maxLeft = -(currentItem.from - wallRight)
        if (clamped < maxLeft) clamped = maxLeft
      }

      const primaryRightWall = context.primaryNearestNeighbors.rightNeighbor
      if (primaryRightWall && !context.slideItemIds.has(primaryRightWall.id)) {
        const primaryEnd = currentItem.from + currentItem.durationInFrames
        const maxRight = primaryRightWall.from - primaryEnd
        if (clamped > maxRight) clamped = maxRight
      }

      return clamped
    },
    [fps],
  )

  const clampSlideDeltaToPreserveTransitionsWithContext = useCallback(
    (requestedDelta: number, context: SlideGestureContext): number =>
      clampSlideDeltaToPreserveTransitionsWithContextImpl(requestedDelta, context, fps),
    [fps],
  )

  const handleMouseMove = useCallback(
    (e: MouseEvent) => {
      if (!stateRef.current.isActive || trackLocked) return

      const deltaX = e.clientX - stateRef.current.startX
      const deltaTime = pixelsToTime(deltaX)
      let deltaFrames = Math.round(deltaTime * fps)
      const mode = stateRef.current.mode

      if (mode === 'slip') {
        const currentItem = getItemFromStore()
        const allItems = useItemsStore.getState().items
        const transitions = useTransitionsStore.getState().transitions
        const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
        const slipResult = resolveSlipDelta({
          currentItem,
          deltaFrames,
          fps,
          clampSlipDelta,
          allItems,
          transitions,
          linkedSelectionEnabled,
        })
        syncSlipPreview({
          itemId: item.id,
          trackId: currentItem.trackId,
          clamped: slipResult.clamped,
        })
        commitDragLocalState({ latestDeltaRef, stateRef, setState }, slipResult)
        useLinkedEditPreviewStore.getState().setUpdates(
          buildSlipLinkedUpdates({
            linkedSelectionEnabled,
            allItems,
            currentItem,
            clamped: slipResult.clamped,
          }),
        )
      } else if (mode === 'slide') {
        const slideContext = slideGestureContextRef.current
        const { leftNeighborId, rightNeighborId } = stateRef.current
        const storeItem = slideContext?.currentItem ?? getItemFromStore()
        const allItems = slideContext?.allItems ?? useItemsStore.getState().items
        const transitions = useTransitionsStore.getState().transitions
        const keyframesByItemId = useKeyframesStore.getState().keyframesByItemId

        deltaFrames = snapSlideDelta({
          slideContext,
          storeItem,
          itemId: item.id,
          leftNeighborId,
          rightNeighborId,
          deltaFrames,
          isSnapEnabled,
          getMagneticSnapTargets,
          getSnapThresholdFrames,
        })
        const slideResult = resolveSlideClamp({
          slideContext,
          storeItem,
          deltaFrames,
          leftNeighborId,
          rightNeighborId,
          allItems,
          transitions,
          keyframesByItemId,
          fps,
          clampSlideDelta,
          clampSlideDeltaWithContext,
          clampSlideDeltaToPreserveTransitionsWithContext,
        })
        const { clamped } = slideResult
        syncSlidePreview({
          itemId: item.id,
          storeItem,
          leftNeighborId,
          rightNeighborId,
          clamped,
        })
        commitDragLocalState({ latestDeltaRef, stateRef, setState }, slideResult)

        const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
        const counterparts = resolveSlideCounterparts({
          slideContext,
          linkedSelectionEnabled,
          allItems,
          storeItem,
          leftNeighborId,
          rightNeighborId,
        })
        const neighbour = (id: string | null) =>
          id ? (slideContext?.itemsById.get(id) ?? allItems.find((i) => i.id === id) ?? null) : null
        const participants = slideContext
          ? slideContext.participantContexts.map((pc) => pc.participant)
          : counterparts
            ? [counterparts.counterpart]
            : []
        const jointSlips = computeJointSlideSlips(
          storeItem,
          neighbour(leftNeighborId),
          neighbour(rightNeighborId),
          participants,
          clamped,
          fps,
        )
        const slidItemSourceDelta = jointSlips.get(storeItem.id) ?? 0
        useLinkedEditPreviewStore.getState().setUpdates(
          buildSlideLinkedUpdates({
            counterparts,
            clamped,
            slidItem: storeItem,
            slidItemSourceDelta,
            fps,
          }),
        )
      }
    },
    [
      pixelsToTime,
      fps,
      trackLocked,
      item.id,
      getItemFromStore,
      clampSlipDelta,
      clampSlideDelta,
      clampSlideDeltaToPreserveTransitionsWithContext,
      clampSlideDeltaWithContext,
      getMagneticSnapTargets,
      getSnapThresholdFrames,
      isSnapEnabled,
    ],
  )

  const handleMouseUp = useCallback(() => {
    if (!stateRef.current.isActive) return

    const { mode } = stateRef.current
    const currentDelta = latestDeltaRef.current
    const clearPreviews = () => {
      useSlipEditPreviewStore.getState().clearPreview()
      useSlideEditPreviewStore.getState().clearPreview()
      useLinkedEditPreviewStore.getState().clear()
    }

    // The session applies the edit asynchronously; the previews stay up until its result lands.
    let pending: Promise<void> | undefined
    try {
      if (currentDelta !== 0) {
        if (mode === 'slip') {
          pending = slipItem(item.id, currentDelta)
        } else if (mode === 'slide') {
          pending = slideItem(item.id, currentDelta)
        }
      }
    } finally {
      clearEditPreviewsAfter(dragGenerationRef.current, pending, clearPreviews)

      setDragState(null)

      setState({
        isActive: false,
        mode: null,
        startX: 0,
        currentDelta: 0,
        leftNeighborId: null,
        rightNeighborId: null,
        isConstrained: false,
        constraintEdge: null,
        constraintLabel: null,
      })
      latestDeltaRef.current = 0
      slideGestureContextRef.current = null
    }
  }, [item.id, setDragState])

  useEffect(() => {
    if (state.isActive) {
      const coalescedMouseMove = createRafCoalescedCallback(handleMouseMove)
      const queueMouseMove = (event: MouseEvent) => coalescedMouseMove.queue(event)
      const handleCoalescedMouseUp = () => {
        coalescedMouseMove.flush()
        handleMouseUp()
      }

      window.addEventListener('mousemove', queueMouseMove)
      window.addEventListener('mouseup', handleCoalescedMouseUp)

      return () => {
        coalescedMouseMove.cancel()
        window.removeEventListener('mousemove', queueMouseMove)
        window.removeEventListener('mouseup', handleCoalescedMouseUp)
      }
    }
  }, [state.isActive, handleMouseMove, handleMouseUp])

  useEffect(
    () => () => {
      pendingStartCleanupRef.current?.()
      if (stateRef.current.isActive) {
        useSlipEditPreviewStore.getState().clearPreview()
        useSlideEditPreviewStore.getState().clearPreview()
        useLinkedEditPreviewStore.getState().clear()
        useSelectionStore.getState().setDragState(null)
        latestDeltaRef.current = 0
      }
      slideGestureContextRef.current = null
    },
    [],
  )

  const handleSlipSlideStart = useCallback(
    (e: React.MouseEvent, mode: 'slip' | 'slide', options?: SlipSlideStartOptions) => {
      if (e.button !== 0) return
      if (trackLocked) return
      if (!isMediaItem(item)) return

      e.stopPropagation()
      pendingStartCleanupRef.current?.()

      if (options?.activateOnMoveThreshold) {
        const startX = e.clientX
        const startY = e.clientY

        const cleanupPendingStart = () => {
          window.removeEventListener('mousemove', checkPendingStart)
          window.removeEventListener('mouseup', cancelPendingStart)
          pendingStartCleanupRef.current = null
        }

        const checkPendingStart = (moveEvent: MouseEvent) => {
          if (
            !hasExceededDragThreshold(
              startX,
              startY,
              moveEvent.clientX,
              moveEvent.clientY,
              DRAG_THRESHOLD_PIXELS,
            )
          ) {
            return
          }

          cleanupPendingStart()
          beginSlipSlideGesture(startX, mode)
        }

        const cancelPendingStart = () => {
          cleanupPendingStart()
        }

        pendingStartCleanupRef.current = cleanupPendingStart
        window.addEventListener('mousemove', checkPendingStart)
        window.addEventListener('mouseup', cancelPendingStart)
        return
      }

      e.preventDefault()
      beginSlipSlideGesture(e.clientX, mode)
    },
    [beginSlipSlideGesture, item, trackLocked],
  )

  return {
    isSlipSlideActive: state.isActive,
    slipSlideMode: state.mode,
    slipSlideDelta: latestDeltaRef.current,
    slipSlideConstrained: state.isConstrained,
    slipSlideConstraintEdge: state.constraintEdge,
    slipSlideConstraintLabel: state.constraintLabel,
    handleSlipSlideStart,
  }
}
