import { useCallback } from 'react'
import { useHotkeys } from 'react-hotkeys-hook'
import { usePlaybackStore } from '@/shared/state/playback'
import { useEditorStore } from '@/shared/state/editor'
import { useItemsStore } from '../../stores/items-store'
import { useKeyframesStore } from '../../stores/keyframes-store'
import {
  joinItems,
  removeItems,
  removeMarker,
  removeTransition,
  rippleDeleteItems,
  updateItemsTransformMap,
} from '../../stores/actions'
import { useSelectionStore } from '@/shared/state/selection'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { canJoinMultipleItems } from '@/features/timeline/utils/clip-utils'
import { canLinkSelection, getEditLockedTrackIds, hasLinkedItems } from '@/features/timeline/utils/linked-items'
import {
  insertFreezeFrame,
  linkItems,
  splitAllItemsAtFrame,
  toggleItemsEnabled,
  trimItemToPlayhead,
  unlinkItems,
} from '../../stores/actions/item-actions'
import type { TransformProperties } from '@/types/transform'
import type { TimelineShortcutCallbacks } from '../use-timeline-shortcuts'
import { useClearKeyframesDialogStore } from '@/shared/state/clear-keyframes-dialog'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import { useKeyframeSelectionStore } from '../../stores/keyframe-selection-store'
import { applyEasyEaseToKeyframes } from '../../stores/actions/keyframe-actions'

export function useEditingShortcuts(callbacks: TimelineShortcutCallbacks) {
  const hotkeys = useResolvedHotkeys()
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const selectedMarkerId = useSelectionStore((s) => s.selectedMarkerId)
  const selectedTransitionId = useSelectionStore((s) => s.selectedTransitionId)
  const editKeyframePanelOpen = useSelectionStore((s) => s.editKeyframePanelOpen)
  const clearSelection = useSelectionStore((s) => s.clearSelection)
  const selectedKeyframes = useKeyframeSelectionStore((s) => s.selectedKeyframes)
  const items = useItemsStore((s) => s.items)
  const keyframeEditorShortcutScopeActive = useEditorStore(
    (s) => s.keyframeEditorShortcutScopeActive,
  )
  const transcriptEditorShortcutScopeActive = useEditorStore(
    (s) => s.transcriptEditorShortcutScopeActive,
  )
  const toggleLinkedSelectionEnabled = useEditorStore((s) => s.toggleLinkedSelectionEnabled)
  const deleteOwnedByPanel =
    keyframeEditorShortcutScopeActive ||
    (editKeyframePanelOpen && selectedKeyframes.length > 0) ||
    transcriptEditorShortcutScopeActive

  const nudgeSelectedVisualItems = useCallback(
    (deltaX: number, deltaY: number) => {
      if (selectedItemIds.length === 0) return
      if (deltaX === 0 && deltaY === 0) return

      const transforms = new Map<string, Partial<TransformProperties>>()
      for (const itemId of selectedItemIds) {
        const item = items.find((entry) => entry.id === itemId)
        if (!item || item.type === 'audio') continue
        const defaultTransform: Partial<TransformProperties> = item.transform ?? { x: 0, y: 0 }
        const nextX = Math.round((defaultTransform.x ?? 0) + deltaX)
        const nextY = Math.round((defaultTransform.y ?? 0) + deltaY)

        transforms.set(itemId, {
          ...defaultTransform,
          x: nextX,
          y: nextY,
        })
      }

      if (transforms.size === 0) return
      updateItemsTransformMap(transforms, { operation: 'move' })
    },
    [selectedItemIds, items],
  )

  useHotkeys(
    hotkeys.DELETE_SELECTED,
    (event) => {
      if (deleteOwnedByPanel) {
        event.preventDefault()
        event.stopPropagation()
        return
      }
      if (selectedTransitionId) {
        event.preventDefault()
        removeTransition(selectedTransitionId)
        clearSelection()
        return
      }
      if (selectedMarkerId) {
        event.preventDefault()
        removeMarker(selectedMarkerId)
        clearSelection()
        return
      }
      if (selectedItemIds.length > 0) {
        event.preventDefault()
        removeItems(selectedItemIds)
        if (callbacks.onDelete) {
          callbacks.onDelete()
        }
      }
    },
    HOTKEY_OPTIONS,
    [
      deleteOwnedByPanel,
      selectedItemIds,
      selectedMarkerId,
      selectedTransitionId,
      removeItems,
      removeMarker,
      removeTransition,
      clearSelection,
      callbacks,
    ],
  )

  useHotkeys(
    hotkeys.DELETE_SELECTED_ALT,
    (event) => {
      if (deleteOwnedByPanel) {
        event.preventDefault()
        event.stopPropagation()
        return
      }
      if (selectedTransitionId) {
        event.preventDefault()
        removeTransition(selectedTransitionId)
        clearSelection()
        return
      }
      if (selectedMarkerId) {
        event.preventDefault()
        removeMarker(selectedMarkerId)
        clearSelection()
        return
      }
      if (selectedItemIds.length > 0) {
        event.preventDefault()
        removeItems(selectedItemIds)
        if (callbacks.onDelete) {
          callbacks.onDelete()
        }
      }
    },
    HOTKEY_OPTIONS,
    [
      deleteOwnedByPanel,
      selectedItemIds,
      selectedMarkerId,
      selectedTransitionId,
      removeItems,
      removeMarker,
      removeTransition,
      clearSelection,
      callbacks,
    ],
  )

  useHotkeys(
    hotkeys.RIPPLE_DELETE,
    (event) => {
      if (deleteOwnedByPanel) {
        event.preventDefault()
        event.stopPropagation()
        return
      }
      if (selectedItemIds.length > 0) {
        event.preventDefault()
        rippleDeleteItems(selectedItemIds)
        clearSelection()
        if (callbacks.onDelete) {
          callbacks.onDelete()
        }
      }
    },
    HOTKEY_OPTIONS,
    [deleteOwnedByPanel, selectedItemIds, rippleDeleteItems, clearSelection, callbacks],
  )

  useHotkeys(
    hotkeys.RIPPLE_DELETE_ALT,
    (event) => {
      if (deleteOwnedByPanel) {
        event.preventDefault()
        event.stopPropagation()
        return
      }
      if (selectedItemIds.length > 0) {
        event.preventDefault()
        rippleDeleteItems(selectedItemIds)
        clearSelection()
        if (callbacks.onDelete) {
          callbacks.onDelete()
        }
      }
    },
    HOTKEY_OPTIONS,
    [deleteOwnedByPanel, selectedItemIds, rippleDeleteItems, clearSelection, callbacks],
  )

  useHotkeys(
    hotkeys.NUDGE_LEFT,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(-1, 0)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_RIGHT,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(1, 0)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_UP,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(0, -1)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_DOWN,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(0, 1)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_LEFT_LARGE,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(-10, 0)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_RIGHT_LARGE,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(10, 0)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_UP_LARGE,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(0, -10)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.NUDGE_DOWN_LARGE,
    (event) => {
      event.preventDefault()
      nudgeSelectedVisualItems(0, 10)
    },
    HOTKEY_OPTIONS,
    [nudgeSelectedVisualItems],
  )

  useHotkeys(
    hotkeys.JOIN_ITEMS,
    (event) => {
      if (selectedItemIds.length < 2) return

      const selectedItems = selectedItemIds
        .map((id) => items.find((i) => i.id === id))
        .filter((item): item is NonNullable<typeof item> => item !== undefined)

      if (selectedItems.length < 2) return

      if (canJoinMultipleItems(selectedItems, getEditLockedTrackIds(useItemsStore.getState().tracks))) {
        event.preventDefault()
        joinItems(selectedItemIds)
      }
    },
    HOTKEY_OPTIONS,
    [selectedItemIds, items, joinItems],
  )

  useHotkeys(
    hotkeys.LINK_AUDIO_VIDEO,
    (event) => {
      if (selectedItemIds.length < 2) return
      if (!canLinkSelection(items, selectedItemIds)) return

      event.preventDefault()
      linkItems(selectedItemIds)
    },
    HOTKEY_OPTIONS,
    [selectedItemIds, items],
  )

  useHotkeys(
    hotkeys.UNLINK_AUDIO_VIDEO,
    (event) => {
      if (selectedItemIds.length === 0) return
      if (!selectedItemIds.some((id) => hasLinkedItems(items, id))) return

      event.preventDefault()
      unlinkItems(selectedItemIds)
    },
    HOTKEY_OPTIONS,
    [selectedItemIds, items],
  )

  useHotkeys(
    hotkeys.TOGGLE_LINKED_SELECTION,
    (event) => {
      event.preventDefault()
      toggleLinkedSelectionEnabled()
    },
    HOTKEY_OPTIONS,
    [toggleLinkedSelectionEnabled],
  )

  const splitAtPlayhead = useCallback((event: KeyboardEvent) => {
    event.preventDefault()
    const { previewFrame, currentFrame } = usePlaybackStore.getState()
    const splitFrame = previewFrame ?? currentFrame
    void splitAllItemsAtFrame(splitFrame)
  }, [])

  useHotkeys(
    hotkeys.SPLIT_AT_PLAYHEAD_ALT,
    splitAtPlayhead,
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [splitAtPlayhead],
  )

  const runTrimToPlayhead = useCallback(
    (edge: 'start' | 'end', mode: 'ripple' | 'plain') => (event: KeyboardEvent) => {
      const { previewFrame, currentFrame } = usePlaybackStore.getState()
      const frame = previewFrame ?? currentFrame
      event.preventDefault()
      void trimItemToPlayhead(null, edge, mode, frame)
    },
    [],
  )

  useHotkeys(
    hotkeys.RIPPLE_TRIM_START,
    runTrimToPlayhead('start', 'ripple'),
    HOTKEY_OPTIONS,
    [runTrimToPlayhead],
  )

  useHotkeys(
    hotkeys.RIPPLE_TRIM_END,
    runTrimToPlayhead('end', 'ripple'),
    HOTKEY_OPTIONS,
    [runTrimToPlayhead],
  )

  useHotkeys(
    hotkeys.TRIM_START_TO_PLAYHEAD,
    runTrimToPlayhead('start', 'plain'),
    HOTKEY_OPTIONS,
    [runTrimToPlayhead],
  )

  useHotkeys(
    hotkeys.TRIM_END_TO_PLAYHEAD,
    runTrimToPlayhead('end', 'plain'),
    HOTKEY_OPTIONS,
    [runTrimToPlayhead],
  )

  useHotkeys(
    hotkeys.FREEZE_FRAME,
    (event) => {
      if (selectedItemIds.length !== 1) return
      const selectedItem = items.find((i) => i.id === selectedItemIds[0])
      if (!selectedItem) return

      event.preventDefault()
      void insertFreezeFrame(selectedItem.id, usePlaybackStore.getState().currentFrame)
    },
    HOTKEY_OPTIONS,
    [selectedItemIds, items],
  )

  useHotkeys(
    hotkeys.TOGGLE_ITEM_ENABLED,
    (event) => {
      if (selectedItemIds.length === 0) return
      event.preventDefault()
      toggleItemsEnabled(selectedItemIds)
    },
    HOTKEY_OPTIONS,
    [selectedItemIds],
  )

  useHotkeys(
    hotkeys.CLEAR_KEYFRAMES,
    (event) => {
      if (selectedItemIds.length === 0) return

      event.preventDefault()

      const storeKeyframes = useKeyframesStore.getState().keyframes
      const itemsWithKeyframes = selectedItemIds.filter((itemId) => {
        const itemKeyframes = storeKeyframes.find((k) => k.itemId === itemId)
        return itemKeyframes?.properties.some((p) => p.keyframes.length > 0)
      })

      if (itemsWithKeyframes.length === 0) return

      useClearKeyframesDialogStore.getState().openClearAll(itemsWithKeyframes)
    },
    HOTKEY_OPTIONS,
    [selectedItemIds],
  )

  useHotkeys(
    hotkeys.EASY_EASE_KEYFRAMES,
    (event) => {
      if (selectedKeyframes.length === 0) return
      event.preventDefault()
      applyEasyEaseToKeyframes(selectedKeyframes)
    },
    {
      ...HOTKEY_OPTIONS,
      enabled:
        !editKeyframePanelOpen &&
        !keyframeEditorShortcutScopeActive &&
        selectedKeyframes.length > 0,
    },
    [editKeyframePanelOpen, keyframeEditorShortcutScopeActive, selectedKeyframes],
  )
}
