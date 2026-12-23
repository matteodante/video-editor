import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore } from '../../stores/items-store'
import { useSessionStore } from '../../stores/session-store'
import { useKeyframesStore } from '../../stores/keyframes-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import { pasteTimelineItems, duplicateItems, removeItems } from '../../stores/actions'
import { expandIdsWithLinkedItems } from '../../stores/actions/linked-edit'
import { useZoomStore } from '../../stores/zoom-store'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { useClipboardStore, type ItemsClipboard } from '@/shared/state/clipboard'
import { useCompositionNavigationStore } from '../../stores/composition-navigation-store'
import { useCompositionsStore } from '../../stores/compositions-store'
import { useKeyframeSelectionStore } from '../../stores/keyframe-selection-store'
import type { TimelineItem } from '@/types/timeline'
import {
  isCompositionWrapperItem,
  wouldCreateCompositionCycle,
} from '../../utils/composition-graph'
import { findNearestAvailableGroupShift } from '../../utils/collision-utils'
import { createClassicTrack } from '../../utils/classic-tracks'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import { findCompatibleTrackForItemType } from '../../utils/track-item-compatibility'
import {
  expandItemIdsWithAttachedCaptions,
  expandSelectionWithLinkedItems,
  filterUnlockedItemIds,
} from '../../utils/linked-items'

// A fast Ctrl+V must wait for the corresponding cut, including on refusal.
let pendingItemCut: { accepted?: ItemsClipboard | null } | undefined

function clipboardSelection(items: TimelineItem[], selectedIds: string[]): TimelineItem[] {
  const linked = useEditorStore.getState().linkedSelectionEnabled
  const ids = new Set(expandIdsWithLinkedItems(items, selectedIds, linked))
  return items.filter((item) => ids.has(item.id))
}

function revealPastedItems(itemIds: readonly string[]): void {
  if (itemIds.length === 0 || typeof window === 'undefined' || typeof document === 'undefined') {
    return
  }

  window.requestAnimationFrame(() => {
    const container = document.querySelector<HTMLElement>('.timeline-container')
    if (!container) {
      return
    }

    const { items } = useItemsStore.getState()
    const { fps } = useTimelineSettingsStore.getState()
    const { pixelsPerSecond } = useZoomStore.getState()
    const pastedItems = items.filter((item) => itemIds.includes(item.id))
    if (pastedItems.length === 0 || fps <= 0) {
      return
    }

    const startPx = Math.min(...pastedItems.map((item) => (item.from / fps) * pixelsPerSecond))
    const endPx = Math.max(
      ...pastedItems.map((item) => ((item.from + item.durationInFrames) / fps) * pixelsPerSecond),
    )
    const padding = 48
    const viewLeft = container.scrollLeft
    const viewRight = container.scrollLeft + container.clientWidth

    if (startPx >= viewLeft + padding && endPx <= viewRight - padding) {
      return
    }

    let nextScrollLeft = container.scrollLeft
    if (startPx < viewLeft + padding) {
      nextScrollLeft = Math.max(0, startPx - padding)
    } else if (endPx > viewRight - padding) {
      nextScrollLeft = Math.max(0, endPx - container.clientWidth + padding)
    }

    container.scrollLeft = nextScrollLeft
  })
}

export function duplicateSelectedTimelineItems(): TimelineItem[] {
  const { selectedItemIds, selectItems } = useSelectionStore.getState()
  if (selectedItemIds.length === 0) return []

  const { items, tracks } = useItemsStore.getState()
  const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
  const baseIds = linkedSelectionEnabled
    ? expandSelectionWithLinkedItems(items, selectedItemIds)
    : selectedItemIds
  const expandedIds = expandItemIdsWithAttachedCaptions(items, baseIds)
  const unlockedIds = filterUnlockedItemIds(items, tracks, expandedIds)
  if (unlockedIds.length === 0) return []

  const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
  const compositionById = useCompositionsStore.getState().compositionById
  const unlockedSet = new Set(unlockedIds)
  const sourceItems = items.filter((item) => {
    if (!unlockedSet.has(item.id)) return false
    if (
      activeCompositionId !== null &&
      isCompositionWrapperItem(item) &&
      wouldCreateCompositionCycle({
        parentCompositionId: activeCompositionId,
        insertedCompositionId: item.compositionId,
        compositionById,
      })
    ) {
      return false
    }
    return true
  })

  if (sourceItems.length === 0) return []

  let groupMinFrom = Infinity
  let groupMaxEnd = -Infinity
  for (const item of sourceItems) {
    if (item.from < groupMinFrom) groupMinFrom = item.from
    const end = item.from + item.durationInFrames
    if (end > groupMaxEnd) groupMaxEnd = end
  }
  const groupSpan = Math.max(1, groupMaxEnd - groupMinFrom)

  const extraShift =
    findNearestAvailableGroupShift(
      sourceItems.map((item) => ({
        id: item.id,
        proposedFrom: item.from + groupSpan,
        durationInFrames: item.durationInFrames,
        trackId: item.trackId,
      })),
      items,
      { preferForwardOnly: true },
    ) ?? 0

  const totalShift = groupSpan + extraShift
  const itemIds = sourceItems.map((item) => item.id)
  const positions = sourceItems.map((item) => ({
    from: Math.round(item.from + totalShift),
    trackId: item.trackId,
  }))

  const createdItems = duplicateItems(itemIds, positions)
  if (createdItems.length > 0) {
    const newIds = createdItems.map((item) => item.id)
    selectItems(newIds)
    revealPastedItems(newIds)
    toast.success(i18n.t('timeline.clipboard.duplicated', { count: createdItems.length }))
  }
  return createdItems
}

export function copySelectedTimelineItems(): void {
  const { selectedItemIds } = useSelectionStore.getState()
  const selectedItems = clipboardSelection(useItemsStore.getState().items, selectedItemIds)
  if (selectedItems.length === 0) return
  useKeyframeSelectionStore.getState().clearClipboard()
  useClipboardStore
    .getState()
    .copyItems(
      selectedItems,
      usePlaybackStore.getState().currentFrame,
      'copy',
      useKeyframesStore.getState().keyframesByItemId,
    )
  toast.success(i18n.t('timeline.clipboard.copied', { count: selectedItems.length }))
}

export function cutSelectedTimelineItems(): void {
  const { selectedItemIds } = useSelectionStore.getState()
  const { items, tracks } = useItemsStore.getState()
  const { copyItems } = useClipboardStore.getState()
  const currentFrame = usePlaybackStore.getState().currentFrame
  const selectedItems = clipboardSelection(items, selectedItemIds)
  if (selectedItems.length === 0) return
  const ids = selectedItems.map((item) => item.id)
  const unlockedIds = filterUnlockedItemIds(items, resolveEffectiveTrackStates(tracks), ids)
  if (unlockedIds.length !== ids.length) return
  const before = useClipboardStore.getState()
  const keys = useKeyframesStore.getState().keyframesByItemId
  const cut: NonNullable<typeof pendingItemCut> = {}
  pendingItemCut = cut
  removeItems(selectedItemIds, [], () => {
    if (pendingItemCut !== cut || useClipboardStore.getState() !== before) return
    useKeyframeSelectionStore.getState().clearClipboard()
    copyItems(selectedItems, currentFrame, 'cut', keys)
    cut.accepted = useClipboardStore.getState().itemsClipboard
    toast.success(i18n.t('timeline.clipboard.cut', { count: selectedItems.length }))
  })
  const afterRemoval = useSelectionStore.getState().selectedItemIds
  void useSessionStore.getState().flush().then(() => {
    if (pendingItemCut !== cut) return
    pendingItemCut = undefined
    // Removing the clips optimistically also prunes their selection.
    // Restore it only on rollback and only if the user hasn't moved on.
    const selection = useSelectionStore.getState()
    const { itemById } = useItemsStore.getState()
    if (!cut.accepted && selection.selectedItemIds === afterRemoval &&
        !selection.selectionType && selectedItemIds.every(id => itemById[id])) {
      selection.selectItems(selectedItemIds)
    }
  })
}

/** Waits for a cut still on its way to the engine; false when the engine refused it, so there is nothing to paste. */
export async function settlePendingItemCut(): Promise<boolean> {
  const cut = pendingItemCut
  if (!cut) return true
  await useSessionStore.getState().flush()
  return Boolean(cut.accepted) && cut.accepted === useClipboardStore.getState().itemsClipboard
}

export function isItemCutPending(): boolean {
  return pendingItemCut !== undefined
}

/** Pastes the copied clips with the first one at `currentFrame`. */
export function pasteTimelineClipboard(currentFrame: number): void {
  const { itemsClipboard } = useClipboardStore.getState()
  if (!itemsClipboard || itemsClipboard.items.length === 0) return
  const { selectItems, activeTrackId } = useSelectionStore.getState()
  const { items: storeItems, tracks } = useItemsStore.getState()
  const usedTrackIds = new Set<string>()
  const linkedGroupMap = new Map<string, string>()

  const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
  const compositionById = useCompositionsStore.getState().compositionById
  const pasteItems =
    activeCompositionId === null
      ? itemsClipboard.items
      : itemsClipboard.items.filter(
          (item) =>
            !isCompositionWrapperItem(item) ||
            !wouldCreateCompositionCycle({
              parentCompositionId: activeCompositionId,
              insertedCompositionId: item.compositionId,
              compositionById,
            }),
        )
  if (pasteItems.length === 0) return

  const preserveSourceTracks = new Set(pasteItems.map((item) => item.trackId)).size > 1
  const orderedPasteItems = [...pasteItems].sort((a, b) => a.from - b.from)
  const minCopiedFrom = orderedPasteItems[0]?.from ?? 0

  const targets = new Map<string, string>()
  const available = resolveEffectiveTrackStates(tracks)
  const nextTracks = [...tracks]
  const positioned = orderedPasteItems.map((itemData) => {
    let targetTrackId = targets.get(itemData.trackId)
    if (!targetTrackId) {
      // A paste lands at the playhead: a track that is occupied there is passed over, and a new one is made
      // when none is free.
      const spans = orderedPasteItems
        .filter((item) => item.trackId === itemData.trackId)
        .map((item) => {
          const from = currentFrame + item.from - minCopiedFrom
          return { from, to: from + item.durationInFrames }
        })
      const isFree = (trackId: string) =>
        !storeItems.some(
          (item) =>
            item.trackId === trackId &&
            spans.some(
              (span) => item.from < span.to && span.from < item.from + item.durationInFrames,
            ),
        )
      let target = findCompatibleTrackForItemType({
        tracks: available.filter((track) => !usedTrackIds.has(track.id) && isFree(track.id)),
        items: storeItems,
        itemType: itemData.type,
        preferredTrackId: preserveSourceTracks
          ? itemData.trackId
          : activeTrackId ?? itemData.trackId,
      })
      if (!target) {
        target = createClassicTrack({
          tracks: nextTracks,
          kind: itemData.type === 'audio' ? 'audio' : 'video',
          order: itemData.type === 'audio'
            ? Math.max(-1, ...nextTracks.map((track) => track.order)) + 1
            : Math.min(1, ...nextTracks.map((track) => track.order)) - 1,
        })
        nextTracks.push(target)
      }
      targetTrackId = target.id
      targets.set(itemData.trackId, targetTrackId)
      usedTrackIds.add(targetTrackId)
    }
    return {
      ...itemData,
      from: currentFrame + itemData.from - minCopiedFrom,
      trackId: targetTrackId,
      linkedGroupId: itemData.linkedGroupId
        ? (linkedGroupMap.get(itemData.linkedGroupId) ??
          linkedGroupMap
            .set(itemData.linkedGroupId, crypto.randomUUID())
            .get(itemData.linkedGroupId))
        : undefined,
    }
  })
  pasteTimelineItems(
    positioned,
    itemsClipboard,
    nextTracks.length !== tracks.length ? nextTracks : undefined,
    (newItems) => {
      const newItemIds = newItems.map((item) => item.id)
      selectItems(newItemIds)
      revealPastedItems(newItemIds)
      const usedTracks = nextTracks.filter((track) => usedTrackIds.has(track.id))
      const pasteTitle = i18n.t('timeline.clipboard.pasted', { count: newItemIds.length })
      if (usedTracks.length === 1) {
        toast.success(pasteTitle, {
          description: usedTracks[0]!.name,
        })
      } else {
        toast.success(pasteTitle)
      }
    },
  )
}
