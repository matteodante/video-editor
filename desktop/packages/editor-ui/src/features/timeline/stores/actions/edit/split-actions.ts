import type { SplitCutCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { toast } from 'sonner'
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
import { getUniqueLinkedItemAnchorIds } from '../../../utils/linked-items'
import {
  isLinkedSelectionEnabled,
  isInTransitionOverlap,
  lockedTrackIds,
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

export async function splitItem(
  id: string,
  splitFrame: number,
  options?: { throwOnRefusal?: boolean },
): Promise<{ leftItem: TimelineItem; rightItem: TimelineItem } | null> {
  const frame = Math.round(splitFrame)
  const initialTrackId = useItemsStore.getState().itemById[id]?.trackId ?? null
  const selectionBefore = [...useSelectionStore.getState().selectedItemIds]

  const runSplit = async (): Promise<{ leftItem: TimelineItem; rightItem: TimelineItem } | null> => {
    const itemsState = useItemsStore.getState()
    const items = itemsState.items
    let targetId = id
    const directItem = itemsState.itemById[id]
    const directSpans =
      directItem !== undefined &&
      frame > directItem.from &&
      frame < directItem.from + directItem.durationInFrames
    if (!directSpans && initialTrackId) {
      // A preceding queued split on the same clip may have moved `frame` onto its right half.
      const replacement = items.find(
        (candidate) =>
          candidate.trackId === initialTrackId &&
          frame > candidate.from &&
          frame < candidate.from + candidate.durationInFrames,
      )
      if (!replacement) return null
      targetId = replacement.id
    }

    const locked = new Set(lockedTrackIds())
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
    const itemsToSplit = allLinked.filter((item) => item.id === targetId || !locked.has(item.trackId))
    if (itemsToSplit.length === 0) return null

    for (const item of itemsToSplit) {
      if (frame <= item.from || frame >= item.from + item.durationInFrames) {
        return null
      }
      const relativeFrame = frame - item.from
      if (isInTransitionOverlap(item.id, relativeFrame, item.durationInFrames)) {
        toast.warning('Cannot split inside a transition zone')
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
          composition_id: getActiveSessionCompositionId(),
          cuts: plannedCuts,
          locked_track_ids: lockedTrackIds(),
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

export async function splitAllItemsAtFrame(splitFrame: number): Promise<number> {
  const frame = Math.round(splitFrame)
  return enqueueSplit(async () => {
    const items = useItemsStore.getState().items
    const locked = new Set(lockedTrackIds())
    const overlappingItemIds = items
      .filter(
        (item) =>
          !locked.has(item.trackId) &&
          frame > item.from &&
          frame < item.from + item.durationInFrames,
      )
      .map((item) => item.id)
    const anchorIds = getUniqueLinkedItemAnchorIds(items, overlappingItemIds)

    if (anchorIds.length === 0) return 0

    const plannedCuts: Array<{ itemId: string; frame: number; newItemId: string }> = []
    const cutItemIds = new Set<string>()
    let groupCount = 0
    let lastGroupLeftIds: string[] = []
    let lastGroupRightIds: string[] = []

    for (const anchorId of anchorIds) {
      const allLinked = getLinkedItemsForEdit(items, anchorId, isLinkedSelectionEnabled())
      const anchor = allLinked.find((item) => item.id === anchorId)
      if (!anchor || locked.has(anchor.trackId)) continue
      const itemsToSplit = allLinked.filter(
        (item) =>
          (item.id === anchorId || !locked.has(item.trackId)) &&
          frame > item.from &&
          frame < item.from + item.durationInFrames,
      )
      if (itemsToSplit.length === 0) continue

      let blockedByTransition = false
      const canSplitGroup = itemsToSplit.every((item) => {
        if (cutItemIds.has(item.id) || locked.has(item.trackId)) return false
        if (frame <= item.from || frame >= item.from + item.durationInFrames) return false
        const relativeFrame = frame - item.from
        if (isInTransitionOverlap(item.id, relativeFrame, item.durationInFrames)) {
          blockedByTransition = true
          return false
        }
        return true
      })

      if (!canSplitGroup) {
        if (blockedByTransition) {
          toast.warning('Cannot split inside a transition zone')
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
    const items = useItemsStore.getState().items
    const locked = new Set(lockedTrackIds())
    const allLinked = getLinkedItemsForEdit(items, id, isLinkedSelectionEnabled())
    const anchor = allLinked.find((item) => item.id === id)
    if (!anchor || locked.has(anchor.trackId)) return 0
    const itemsToSplit = allLinked.filter((item) => item.id === id || !locked.has(item.trackId))
    if (itemsToSplit.length === 0) return 0

    const plannedCuts: Array<{ itemId: string; frame: number; newItemId: string }> = []
    let appliedFrames = 0
    for (const frame of sorted) {
      const canSplitFrame = itemsToSplit.every((item) => {
        if (frame <= item.from || frame >= item.from + item.durationInFrames) return false
        const relativeFrame = frame - item.from
        return !isInTransitionOverlap(item.id, relativeFrame, item.durationInFrames)
      })
      if (!canSplitFrame) continue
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
