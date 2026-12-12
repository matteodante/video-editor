import type { SplitCutCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { toast } from 'sonner'
import { useItemsStore } from '../../items-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useTransitionsStore } from '../../transitions-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { seedSplitCuts } from '../../display-meta-seed'
import { notifyRefusedChange } from '../../session-refusal'
import { useSelectionStore } from '@/shared/state/selection'
import { execute, applyTransitionRepairs, reportSessionTransitionBreakages } from '../shared'
import { getLinkedItemsForEdit } from '../linked-edit'
import { getUniqueLinkedItemAnchorIds } from '../../../utils/linked-items'
import { applySplitBookkeeping, type SplitResultEntry } from '../split-bookkeeping'
import { isLinkedSelectionEnabled, isInTransitionOverlap, requestPostEditWarmForItems } from './shared'
import { emitUiSound } from '@/shared/ui/ui-sound'

let splitChain: Promise<unknown> = Promise.resolve()

function sameIdList(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((id, index) => id === b[index])
}

function canDispatchSessionSplit(): boolean {
  const state = useSessionStore.getState()
  return (
    state.sessionOpen &&
    state.transactionDepth === 0 &&
    typeof window !== 'undefined' &&
    Boolean(window.editorHost?.session)
  )
}

function lockedTrackIds(): string[] {
  return useItemsStore
    .getState()
    .tracks.filter((track) => track.locked)
    .map((track) => track.id)
}

/**
 * Synchronous store-level split reserved strictly for synchronous Studio SDK transactions.
 * Interactive UI callers must use `splitItem` (authoritative Rust `splitItems`).
 */
export function splitItemSync(
  id: string,
  splitFrame: number,
): { leftItem: TimelineItem; rightItem: TimelineItem } | null {
  const items = useItemsStore.getState().items
  const itemsToSplit = getLinkedItemsForEdit(items, id, isLinkedSelectionEnabled())

  for (const item of itemsToSplit) {
    if (splitFrame <= item.from || splitFrame >= item.from + item.durationInFrames) {
      return null
    }
    const relativeFrame = splitFrame - item.from
    if (isInTransitionOverlap(item.id, relativeFrame, item.durationInFrames)) {
      toast.warning('Cannot split inside a transition zone')
      emitUiSound('error')
      return null
    }
  }

  const result = execute(
    'SPLIT_ITEM',
    () => {
      const itemsStore = useItemsStore.getState()
      const splitResults = itemsToSplit
        .map((item) => ({
          originalId: item.id,
          originalLinkedGroupId: item.linkedGroupId,
          result: itemsStore._splitItem(item.id, splitFrame),
        }))
        .filter((entry): entry is SplitResultEntry => entry.result !== null)

      const anchorResult = splitResults.find((entry) => entry.originalId === id)?.result ?? null
      if (!anchorResult) return null

      applySplitBookkeeping(splitResults)

      useSelectionStore
        .getState()
        .selectItems(splitResults.map((entry) => entry.result.leftItem.id))

      useTimelineSettingsStore.getState().markDirty()
      return anchorResult
    },
    { id, splitFrame },
  )

  if (result) emitUiSound('confirm')
  return result
}

export async function splitItem(
  id: string,
  splitFrame: number,
): Promise<{ leftItem: TimelineItem; rightItem: TimelineItem } | null> {
  if (!canDispatchSessionSplit()) {
    return splitItemSync(id, splitFrame)
  }

  const frame = Math.round(splitFrame)
  const initialTrackId = useItemsStore.getState().itemById[id]?.trackId ?? null
  const selectionBefore = [...useSelectionStore.getState().selectedItemIds]

  const runSplit = async (): Promise<{ leftItem: TimelineItem; rightItem: TimelineItem } | null> => {
    if (!canDispatchSessionSplit()) {
      return splitItemSync(id, frame)
    }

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

    const itemsToSplit = getLinkedItemsForEdit(items, targetId, isLinkedSelectionEnabled())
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
        useSelectionStore.getState().selectItems(plannedCuts.map((cut) => cut.itemId))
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
      notifyRefusedChange(error)
      emitUiSound('error')
      return null
    }
  }

  const next = splitChain.then(runSplit, runSplit)
  splitChain = next.then(
    () => undefined,
    () => undefined,
  )
  return next
}

export async function splitAllItemsAtFrame(splitFrame: number): Promise<number> {
  const items = useItemsStore.getState().items
  const frame = Math.round(splitFrame)
  const overlappingItemIds = items
    .filter((item) => frame > item.from && frame < item.from + item.durationInFrames)
    .map((item) => item.id)
  const anchorIds = getUniqueLinkedItemAnchorIds(items, overlappingItemIds)

  if (anchorIds.length === 0) return 0

  if (canDispatchSessionSplit()) {
    const locked = new Set(lockedTrackIds())
    const plannedCuts: Array<{ itemId: string; frame: number; newItemId: string }> = []
    const cutItemIds = new Set<string>()
    let groupCount = 0
    let lastGroupLeftIds: string[] = []

    for (const anchorId of anchorIds) {
      const itemsToSplit = getLinkedItemsForEdit(items, anchorId, isLinkedSelectionEnabled())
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
      for (const item of itemsToSplit) {
        cutItemIds.add(item.id)
        lastGroupLeftIds.push(item.id)
        plannedCuts.push({ itemId: item.id, frame, newItemId: crypto.randomUUID() })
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
        useSelectionStore.getState().selectItems(lastGroupLeftIds)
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
  }

  let splitCount = 0
  execute(
    'SPLIT_ALL_ITEMS_AT_FRAME',
    () => {
      for (const anchorId of anchorIds) {
        const currentItems = useItemsStore.getState().items
        const itemsToSplit = getLinkedItemsForEdit(
          currentItems,
          anchorId,
          isLinkedSelectionEnabled(),
        )
        if (itemsToSplit.length === 0) continue

        let blockedByTransition = false
        const canSplitGroup = itemsToSplit.every((item) => {
          if (frame <= item.from || frame >= item.from + item.durationInFrames) {
            return false
          }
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

        const splitResults = itemsToSplit
          .map((item) => ({
            originalId: item.id,
            originalLinkedGroupId: item.linkedGroupId,
            result: useItemsStore.getState()._splitItem(item.id, frame),
          }))
          .filter((entry): entry is SplitResultEntry => entry.result !== null)

        const anchorResult =
          splitResults.find((entry) => entry.originalId === anchorId)?.result ?? null
        if (!anchorResult) continue

        applySplitBookkeeping(splitResults)
        useSelectionStore
          .getState()
          .selectItems(splitResults.map((entry) => entry.result.leftItem.id))
        splitCount += 1
      }

      if (splitCount > 0) {
        useTimelineSettingsStore.getState().markDirty()
      }
    },
    { ids: anchorIds, splitFrame: frame },
  )

  if (splitCount > 0) emitUiSound('confirm')
  return splitCount
}

export async function splitItemAtFrames(id: string, splitFrames: number[]): Promise<number> {
  if (splitFrames.length === 0) return 0

  const sorted = Array.from(new Set(splitFrames.map((f) => Math.round(f)))).sort((a, b) => b - a)

  if (canDispatchSessionSplit()) {
    const items = useItemsStore.getState().items
    const itemsToSplit = getLinkedItemsForEdit(items, id, isLinkedSelectionEnabled())
    if (itemsToSplit.length === 0) return 0

    const locked = new Set(lockedTrackIds())
    if (itemsToSplit.some((item) => locked.has(item.trackId))) return 0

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
  }

  let splitCount = 0
  execute(
    'SPLIT_ITEM_MULTI',
    () => {
      const itemsToSplit = getLinkedItemsForEdit(
        useItemsStore.getState().items,
        id,
        isLinkedSelectionEnabled(),
      )
      if (itemsToSplit.length === 0) return

      const rightIdsByOriginalId = new Map(itemsToSplit.map((item) => [item.id, [] as string[]]))

      for (const frame of sorted) {
        const currentItemsById = useItemsStore.getState().itemById
        const canSplitFrame = itemsToSplit.every((item) => {
          const currentItem = currentItemsById[item.id]
          if (!currentItem) return false
          if (
            frame <= currentItem.from ||
            frame >= currentItem.from + currentItem.durationInFrames
          ) {
            return false
          }
          const relativeFrame = frame - currentItem.from
          return !isInTransitionOverlap(currentItem.id, relativeFrame, currentItem.durationInFrames)
        })

        if (!canSplitFrame) continue

        const frameSplitResults = itemsToSplit
          .map((item) => ({
            originalId: item.id,
            originalLinkedGroupId: item.linkedGroupId,
            result: useItemsStore.getState()._splitItem(item.id, frame),
          }))
          .filter((entry): entry is SplitResultEntry => entry.result !== null)

        if (frameSplitResults.length !== itemsToSplit.length) continue

        applySplitBookkeeping(frameSplitResults)
        splitCount++

        for (const entry of frameSplitResults) {
          rightIdsByOriginalId.get(entry.originalId)?.push(entry.result.rightItem.id)
          applyTransitionRepairs([entry.result.leftItem.id, entry.result.rightItem.id])
        }
      }

      if (splitCount > 0) {
        for (const [originalId, rightIds] of rightIdsByOriginalId) {
          for (const rightId of rightIds) {
            useItemsStore.getState()._updateItem(rightId, { fadeIn: 0 })
          }
          for (let index = 1; index < rightIds.length; index += 1) {
            useItemsStore.getState()._updateItem(rightIds[index]!, { fadeOut: 0 })
          }
          useItemsStore.getState()._updateItem(originalId, { fadeOut: 0 })
        }
      }

      useTimelineSettingsStore.getState().markDirty()
    },
    { id, splitFrames: sorted },
  )

  return splitCount
}
