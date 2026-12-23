import { useHotkeys } from 'react-hotkeys-hook'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { useClipboardStore } from '@/shared/state/clipboard'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import { updateTransition } from '../../stores/actions'
import { useKeyframeSelectionStore } from '../../stores/keyframe-selection-store'
import { useTransitionsStore } from '../../stores/transitions-store'
import { handleTranscriptClipboardCopy } from '../../utils/transcript-copy-bridge'
import {
  copySelectedTimelineItems,
  cutSelectedTimelineItems,
  duplicateSelectedTimelineItems,
  isItemCutPending,
  pasteTimelineClipboard,
  settlePendingItemCut,
} from './timeline-clipboard'

export function useClipboardShortcuts() {
  const hotkeys = useResolvedHotkeys()
  const hasSelectedItems = useSelectionStore((s) => s.selectedItemIds.length > 0)
  const hasSelectedKeyframes = useKeyframeSelectionStore((s) => s.selectedKeyframes.length > 0)
  const options = {
    ...HOTKEY_OPTIONS,
    eventListenerOptions: { capture: true } as const,
    enabled: !hasSelectedKeyframes,
  }

  useHotkeys(
    hotkeys.COPY,
    (event) => {
      if (handleTranscriptClipboardCopy(false)) {
        event.preventDefault()
        return
      }
      const { selectedTransitionId, selectedItemIds } = useSelectionStore.getState()
      if (selectedTransitionId) {
        event.preventDefault()
        const transition = useTransitionsStore
          .getState()
          .transitions.find((entry) => entry.id === selectedTransitionId)
        if (!transition) return
        useKeyframeSelectionStore.getState().clearClipboard()
        useClipboardStore.getState().copyTransition({
          presentation: transition.presentation,
          direction: transition.direction,
          timing: transition.timing,
          durationInFrames: transition.durationInFrames,
        })
        toast.success(i18n.t('timeline.clipboard.transitionCopied'))
        return
      }
      if (selectedItemIds.length === 0) return
      event.preventDefault()
      copySelectedTimelineItems()
    },
    options,
  )

  useHotkeys(
    hotkeys.CUT,
    (event) => {
      if (handleTranscriptClipboardCopy(true)) {
        event.preventDefault()
        return
      }
      if (useSelectionStore.getState().selectedItemIds.length === 0) return
      event.preventDefault()
      cutSelectedTimelineItems()
    },
    options,
  )

  useHotkeys(
    hotkeys.PASTE,
    async (event) => {
      if (useKeyframeSelectionStore.getState().pendingCut) return
      const { currentFrame } = usePlaybackStore.getState()
      const { selectedTransitionId } = useSelectionStore.getState()
      if (isItemCutPending()) {
        event.preventDefault()
        if (!(await settlePendingItemCut())) return
      }
      const { transitionClipboard, itemsClipboard } = useClipboardStore.getState()
      if (selectedTransitionId && transitionClipboard) {
        event.preventDefault()
        updateTransition(selectedTransitionId, {
          presentation: transitionClipboard.presentation,
          direction: transitionClipboard.direction,
          timing: transitionClipboard.timing,
          durationInFrames: transitionClipboard.durationInFrames,
        })
        toast.success(i18n.t('timeline.clipboard.transitionPasted'))
        return
      }
      if (!itemsClipboard || itemsClipboard.items.length === 0) return
      event.preventDefault()
      pasteTimelineClipboard(currentFrame)
    },
    options,
  )

  useHotkeys(
    hotkeys.DUPLICATE_SELECTED,
    (event) => {
      if (useSelectionStore.getState().selectedItemIds.length === 0) return
      event.preventDefault()
      duplicateSelectedTimelineItems()
    },
    { ...options, enabled: !hasSelectedKeyframes && hasSelectedItems },
  )
}
