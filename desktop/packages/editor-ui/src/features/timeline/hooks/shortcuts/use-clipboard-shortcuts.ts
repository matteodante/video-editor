import { useHotkeys } from 'react-hotkeys-hook'
import { toast } from 'sonner'
import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore } from '../../stores/items-store'
import { useSessionStore } from '../../stores/session-store'
import { useKeyframesStore } from '../../stores/keyframes-store'
import { useTransitionsStore } from '../../stores/transitions-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import { pasteTimelineItems, duplicateItems, removeItems, updateTransition } from '../../stores/actions'
import { expandIdsWithLinkedItems } from '../../stores/actions/linked-edit'
import { useZoomStore } from '../../stores/zoom-store'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { useClipboardStore, type ItemsClipboard } from '@/shared/state/clipboard'
import { useCompositionNavigationStore } from '../../stores/composition-navigation-store'
import { useCompositionsStore } from '../../stores/compositions-store'
import { useKeyframeSelectionStore } from '../../stores/keyframe-selection-store'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import type { Transition } from '@/types/transition'
import type { TimelineItem } from '@/types/timeline'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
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
import { handleTranscriptClipboardCopy } from '../../utils/transcript-copy-bridge'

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
    toast.success(
      createdItems.length === 1 ? 'Duplicated 1 item' : `Duplicated ${createdItems.length} items`,
    )
  }
  return createdItems
}

export function useClipboardShortcuts() {
  const hotkeys = useResolvedHotkeys()
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const selectedTransitionId = useSelectionStore((s) => s.selectedTransitionId)
  const selectedKeyframes = useKeyframeSelectionStore((s) => s.selectedKeyframes)
  const selectItems = useSelectionStore((s) => s.selectItems)
  const activeTrackId = useSelectionStore((s) => s.activeTrackId)
  const items = useItemsStore((s) => s.items)
  const transitions = useTransitionsStore((s) => s.transitions)
  const tracks = useItemsStore((s) => s.tracks)
  const copyTransition = useClipboardStore((s) => s.copyTransition)
  const transitionClipboard = useClipboardStore((s) => s.transitionClipboard)
  const copyItems = useClipboardStore((s) => s.copyItems)
  const clipboardHotkeyOptions = {
    ...HOTKEY_OPTIONS,
    eventListenerOptions: { capture: true } as const,
  }

  useHotkeys(
    hotkeys.COPY,
    (event) => {
      if (handleTranscriptClipboardCopy(false)) {
        event.preventDefault()
        return
      }
      if (selectedTransitionId) {
        event.preventDefault()
        const transition = transitions.find((t: Transition) => t.id === selectedTransitionId)
        if (transition) {
          useKeyframeSelectionStore.getState().clearClipboard()
          copyTransition({
            presentation: transition.presentation,
            direction: transition.direction,
            timing: transition.timing,
            durationInFrames: transition.durationInFrames,
          })
          toast.success('Copied transition settings')
        }
        return
      }
      if (selectedItemIds.length > 0) {
        event.preventDefault()
        const currentFrame = usePlaybackStore.getState().currentFrame
        const selectedItems = clipboardSelection(items, selectedItemIds)
        if (selectedItems.length > 0) {
          useKeyframeSelectionStore.getState().clearClipboard()
          copyItems(selectedItems, currentFrame, 'copy', useKeyframesStore.getState().keyframesByItemId)
          toast.success(
            selectedItems.length === 1 ? 'Copied 1 item' : `Copied ${selectedItems.length} items`,
          )
        }
      }
    },
    { ...clipboardHotkeyOptions, enabled: selectedKeyframes.length === 0 },
    [
      selectedTransitionId,
      transitions,
      copyTransition,
      selectedItemIds,
      items,
      copyItems,
      selectedKeyframes.length,
    ],
  )

  useHotkeys(
    hotkeys.CUT,
    (event) => {
      if (handleTranscriptClipboardCopy(true)) {
        event.preventDefault()
        return
      }
      if (selectedItemIds.length > 0) {
        event.preventDefault()
        const currentFrame = usePlaybackStore.getState().currentFrame
        const selectedItems = clipboardSelection(items, selectedItemIds)
        if (selectedItems.length > 0) {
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
            toast.success(
              selectedItems.length === 1 ? 'Cut 1 item' : `Cut ${selectedItems.length} items`,
            )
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
      }
    },
    { ...clipboardHotkeyOptions, enabled: selectedKeyframes.length === 0 },
    [selectedItemIds, items, tracks, copyItems, removeItems, selectedKeyframes.length],
  )

  useHotkeys(
    hotkeys.PASTE,
    async (event) => {
      if (useKeyframeSelectionStore.getState().pendingCut) return
      const currentFrame = usePlaybackStore.getState().currentFrame
      const cut = pendingItemCut
      if (cut) {
        event.preventDefault()
        await useSessionStore.getState().flush()
        if (!cut.accepted || cut.accepted !== useClipboardStore.getState().itemsClipboard) return
      }
      const itemsClipboard = useClipboardStore.getState().itemsClipboard
      if (selectedTransitionId && transitionClipboard) {
        event.preventDefault()
        updateTransition(selectedTransitionId, {
          presentation: transitionClipboard.presentation,
          direction: transitionClipboard.direction,
          timing: transitionClipboard.timing,
          durationInFrames: transitionClipboard.durationInFrames,
        })
        toast.success('Pasted transition settings')
        return
      }
      if (itemsClipboard && itemsClipboard.items.length > 0) {
        event.preventDefault()
        const storeItems = useItemsStore.getState().items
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
            const pasteTitle =
              newItemIds.length === 1 ? 'Pasted 1 item' : `Pasted ${newItemIds.length} items`
            if (usedTracks.length === 1) {
              toast.success(pasteTitle, {
                description: `Track: ${usedTracks[0]!.name.replace(/^Track\s+/i, '')}`,
              })
            } else {
              toast.success(pasteTitle)
            }
          },
        )
      }
    },
    { ...clipboardHotkeyOptions, enabled: selectedKeyframes.length === 0 },
    [
      selectedTransitionId,
      transitionClipboard,
      updateTransition,
      tracks,
      pasteTimelineItems,
      selectItems,
      activeTrackId,
      selectedKeyframes.length,
    ],
  )

  useHotkeys(
    hotkeys.DUPLICATE_SELECTED,
    (event) => {
      if (useSelectionStore.getState().selectedItemIds.length === 0) {
        return
      }
      event.preventDefault()
      duplicateSelectedTimelineItems()
    },
    { ...clipboardHotkeyOptions, enabled: selectedKeyframes.length === 0 && selectedItemIds.length > 0 },
    [selectedItemIds.length, selectedKeyframes.length],
  )
}
