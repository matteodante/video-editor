import type { SplitCutCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { useItemsStore } from '../../items-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useTransitionsStore } from '../../transitions-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { seedSplitCuts } from '../../display-meta-seed'
import { notifyRefusedChange } from '../../session-refusal'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { reportSessionTransitionBreakages } from '../shared'
import { getLinkedItemsForEdit } from '../linked-edit'
import { getEditLockedTrackIds, getUniqueLinkedItemAnchorIds } from '../../../utils/linked-items'
import {
  isLinkedSelectionEnabled,
  isInTransitionOverlap,
  requestPostEditWarmForItems,
} from './shared'
import { emitUiSound } from '@/shared/ui/ui-sound'

let splitChain: Promise<unknown> = Promise.resolve()

function enqueueSplit<T>(task: () => Promise<T>): Promise<T> {
  const next = splitChain.then(task, task)
  splitChain = next.then(
    () => undefined,
    () => undefined,
  )
  return next
}

function sameIdList(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((id, index) => id === b[index])
}

function spansCut(item: TimelineItem, frame: number): boolean {
  return frame > item.from && frame < item.from + item.durationInFrames
}

export async function splitItem(
  id: string,
  splitFrame: number,
  options?: { throwOnRefusal?: boolean },
): Promise<{ leftItem: TimelineItem; rightItem: TimelineItem } | null> {
  const frame = Math.round(splitFrame)
  const initial = useItemsStore.getState().itemById[id]
  if (!initial || !spansCut(initial, frame)) return null
  const compositionId = getActiveSessionCompositionId()
  const selectionBefore = [...useSelectionStore.getState().selectedItemIds]

  const runSplit = async (): Promise<{ leftItem: TimelineItem; rightItem: TimelineItem } | null> => {
    const itemsState = useItemsStore.getState()
    const items = itemsState.items
    let targetId = id
    const directItem = itemsState.itemById[id]
    if (!directItem || getActiveSessionCompositionId() !== compositionId) return null
    if (!spansCut(directItem, frame)) {
      // A preceding queued split on the same clip may have moved `frame` onto its right half.
      const replacement = items.find(
        (candidate) =>
          candidate.trackId === initial.trackId &&
          candidate.type === initial.type &&
          candidate.mediaId === initial.mediaId &&
          candidate.originId === directItem.originId &&
          candidate.from >= directItem.from + directItem.durationInFrames &&
          candidate.from + candidate.durationInFrames <= initial.from + initial.durationInFrames &&
          spansCut(candidate, frame),
      )
      if (!replacement) return null
      targetId = replacement.id
    }

    const locked = new Set(getEditLockedTrackIds(itemsState.tracks))
    const allLinked = getLinkedItemsForEdit(items, targetId, isLinkedSelectionEnabled())
    const anchor = allLinked.find((item) => item.id === targetId)
    if (!anchor) return null
    if (locked.has(anchor.trackId)) {
      const err = new Error(`track \`${anchor.trackId}\` is locked`)
      if (options?.throwOnRefusal) throw err
      notifyRefusedChange(err)
      emitUiSound('error')
      return null
    }
    const itemsToSplit = allLinked.filter((item) => !locked.has(item.trackId) && spansCut(item, frame))
    if (itemsToSplit.length === 0) return null

    for (const item of itemsToSplit) {
      const relativeFrame = frame - item.from
      if (isInTransitionOverlap(item.id, relativeFrame, item.durationInFrames)) {
        toast.warning(i18n.t('timeline.clipboard.splitInTransition'))
        emitUiSound('error')
        return null
      }
    }

    const plannedCuts: Array<{ itemId: string; frame: number; newItemId: string }> = itemsToSplit.map(
      (item) => ({
        itemId: item.id,
        frame,
        newItemId: crypto.randomUUID(),
      }),
    )
    const anchorCut = plannedCuts.find((cut) => cut.itemId === targetId)
    const anchorBefore = itemsToSplit.find((item) => item.id === targetId)
    if (!anchorCut || !anchorBefore) return null

    const transitionsBefore = useTransitionsStore.getState().transitions
    try {
      const delta = await useSessionStore.getState().dispatchCommand(
        {
          op: 'splitItems',
          composition_id: compositionId,
          cuts: plannedCuts,
          locked_track_ids: Array.from(locked),
        },
        { type: 'SPLIT_ITEM', payload: { id: targetId, splitFrame: frame } },
        undefined,
        undefined,
        { itemsById: seedSplitCuts(items, plannedCuts) },
      )
      if (!delta) return null
      useTimelineSettingsStore.getState().markDirty()
      if (sameIdList(useSelectionStore.getState().selectedItemIds, selectionBefore)) {
        const selectRight = usePlaybackStore.getState().currentFrame >= frame
        useSelectionStore
          .getState()
          .selectItems(plannedCuts.map((cut) => (selectRight ? cut.newItemId : cut.itemId)))
      }
      requestPostEditWarmForItems(delta.affectedItemIds)
      reportSessionTransitionBreakages(delta, transitionsBefore)
      emitUiSound('confirm')
      const itemById = useItemsStore.getState().itemById
      const leftItem =
        itemById[anchorCut.itemId] ??
        ({
          ...anchorBefore,
          durationInFrames: frame - anchorBefore.from,
        } as TimelineItem)
      const rightItem =
        itemById[anchorCut.newItemId] ??
        ({
          ...anchorBefore,
          id: anchorCut.newItemId,
          from: frame,
          durationInFrames: anchorBefore.from + anchorBefore.durationInFrames - frame,
        } as TimelineItem)
      return { leftItem, rightItem }
    } catch (error) {
      if (options?.throwOnRefusal) throw error
      notifyRefusedChange(error)
      emitUiSound('error')
      return null
    }
  }

  return enqueueSplit(runSplit)
}

/** Cuts the selected clips under `splitFrame`, or every track when none of them is there. */
export async function splitAllItemsAtFrame(splitFrame: number): Promise<number> {
  const frame = Math.round(splitFrame)
  return enqueueSplit(async () => {
    const { items, tracks } = useItemsStore.getState()
    // Read here, not before the wait: the cut ahead in the queue moves the selection to its right half.
    const selected = new Set(useSelectionStore.getState().selectedItemIds)
    const locked = new Set(getEditLockedTrackIds(tracks))
    const crossing = items.filter((item) => spansCut(item, frame))
    const crossingSelection = crossing.filter((item) => selected.has(item.id))
    const overlappingItemIds = (crossingSelection.length > 0 ? crossingSelection : crossing)
      .filter((item) => !locked.has(item.trackId))
      .map((item) => item.id)
    const linkedSelection = isLinkedSelectionEnabled()
    const anchorIds = linkedSelection
      ? getUniqueLinkedItemAnchorIds(items, overlappingItemIds)
      : overlappingItemIds

    if (anchorIds.length === 0) return 0

    const plannedCuts: Array<{ itemId: string; frame: number; newItemId: string }> = []
    const cutItemIds = new Set<string>()
    let groupCount = 0
    let lastGroupLeftIds: string[] = []
    let lastGroupRightIds: string[] = []

    for (const anchorId of anchorIds) {
      const allLinked = getLinkedItemsForEdit(items, anchorId, linkedSelection)
      const anchor = allLinked.find((item) => item.id === anchorId)
      if (!anchor || locked.has(anchor.trackId)) continue
      const itemsToSplit = allLinked.filter((item) => !locked.has(item.trackId) && spansCut(item, frame))
      if (itemsToSplit.length === 0) continue

      let blockedByTransition = false
      const canSplitGroup = itemsToSplit.every((item) => {
        if (cutItemIds.has(item.id)) return false
        const relativeFrame = frame - item.from
        if (isInTransitionOverlap(item.id, relativeFrame, item.durationInFrames)) {
          blockedByTransition = true
          return false
        }
        return true
      })

      if (!canSplitGroup) {
        if (blockedByTransition) {
          toast.warning(i18n.t('timeline.clipboard.splitInTransition'))
          emitUiSound('error')
        }
        continue
      }

      lastGroupLeftIds = []
      lastGroupRightIds = []
      for (const item of itemsToSplit) {
        const newItemId = crypto.randomUUID()
        cutItemIds.add(item.id)
        lastGroupLeftIds.push(item.id)
        lastGroupRightIds.push(newItemId)
        plannedCuts.push({ itemId: item.id, frame, newItemId })
      }
      groupCount += 1
    }

    if (plannedCuts.length === 0) return 0

    const selectionBefore = [...useSelectionStore.getState().selectedItemIds]
    const transitionsBefore = useTransitionsStore.getState().transitions
    try {
      const delta = await useSessionStore.getState().dispatchCommand(
        {
          op: 'splitItems',
          composition_id: getActiveSessionCompositionId(),
          cuts: plannedCuts,
          locked_track_ids: Array.from(locked),
        },
        { type: 'SPLIT_ALL_ITEMS_AT_FRAME', payload: { ids: anchorIds, splitFrame: frame } },
        undefined,
        undefined,
        { itemsById: seedSplitCuts(items, plannedCuts) },
      )
      if (!delta) return 0
      if (sameIdList(useSelectionStore.getState().selectedItemIds, selectionBefore)) {
        const selectRight = usePlaybackStore.getState().currentFrame >= frame
        const cutByItemId = new Map(plannedCuts.map((cut) => [cut.itemId, cut]))
        const selectedSplitIds = selectionBefore
          .map((itemId) => cutByItemId.get(itemId))
          .filter((cut): cut is NonNullable<typeof cut> => cut !== undefined)
          .map((cut) => (selectRight ? cut.newItemId : cut.itemId))
        const nextSelection =
          selectedSplitIds.length > 0
            ? selectedSplitIds
            : selectRight
              ? lastGroupRightIds
              : lastGroupLeftIds
        useSelectionStore.getState().selectItems(nextSelection)
      }
      useTimelineSettingsStore.getState().markDirty()
      requestPostEditWarmForItems(delta.affectedItemIds)
      reportSessionTransitionBreakages(delta, transitionsBefore)
      emitUiSound('confirm')
      return groupCount
    } catch (error) {
      notifyRefusedChange(error)
      emitUiSound('error')
      return 0
    }
  })
}

export async function splitItemAtFrames(id: string, splitFrames: number[]): Promise<number> {
  if (splitFrames.length === 0) return 0

  const sorted = Array.from(new Set(splitFrames.map((f) => Math.round(f)))).sort((a, b) => b - a)
  return enqueueSplit(async () => {
    const { items, tracks } = useItemsStore.getState()
    const locked = new Set(getEditLockedTrackIds(tracks))
    const allLinked = getLinkedItemsForEdit(items, id, isLinkedSelectionEnabled())
    const anchor = allLinked.find((item) => item.id === id)
    if (!anchor || locked.has(anchor.trackId)) return 0
    const unlocked = allLinked.filter((item) => !locked.has(item.trackId))

    const plannedCuts: Array<{ itemId: string; frame: number; newItemId: string }> = []
    let appliedFrames = 0
    for (const frame of sorted) {
      if (!spansCut(anchor, frame)) continue
      const itemsToSplit = unlocked.filter((item) => spansCut(item, frame))
      if (itemsToSplit.some((item) =>
        isInTransitionOverlap(item.id, frame - item.from, item.durationInFrames)
      )) continue
      for (const item of itemsToSplit) {
        plannedCuts.push({ itemId: item.id, frame, newItemId: crypto.randomUUID() })
      }
      appliedFrames += 1
    }

    if (plannedCuts.length === 0) return 0

    const transitionsBefore = useTransitionsStore.getState().transitions
    try {
      const delta = await useSessionStore.getState().dispatchCommand(
        {
          op: 'splitItems',
          composition_id: getActiveSessionCompositionId(),
          cuts: plannedCuts as SplitCutCommand[],
          locked_track_ids: Array.from(locked),
        },
        { type: 'SPLIT_ITEM_MULTI', payload: { id, splitFrames: sorted } },
        undefined,
        undefined,
        { itemsById: seedSplitCuts(items, plannedCuts) },
      )
      if (!delta) return 0
      useTimelineSettingsStore.getState().markDirty()
      requestPostEditWarmForItems(delta.affectedItemIds)
      reportSessionTransitionBreakages(delta, transitionsBefore)
      return appliedFrames
    } catch (error) {
      notifyRefusedChange(error)
      return 0
    }
  })
}
