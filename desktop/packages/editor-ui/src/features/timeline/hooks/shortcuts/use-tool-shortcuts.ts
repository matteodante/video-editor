import { useHotkeys } from 'react-hotkeys-hook'
import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore } from '../../stores/items-store'
import { splitItem } from '../../stores/actions'
import { useSelectionStore } from '@/shared/state/selection'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import type { TimelineShortcutCallbacks } from '../use-timeline-shortcuts'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import { SLIP_SLIDE_TOOLS_ENABLED } from '../../constants'

export function useToolShortcuts(callbacks: TimelineShortcutCallbacks) {
  const hotkeys = useResolvedHotkeys()
  const activeTool = useSelectionStore((s) => s.activeTool)
  const setActiveTool = useSelectionStore((s) => s.setActiveTool)

  useHotkeys(
    hotkeys.SELECTION_TOOL,
    (event) => {
      event.preventDefault()
      setActiveTool('select')
    },
    HOTKEY_OPTIONS,
    [setActiveTool],
  )

  useHotkeys(
    hotkeys.TRIM_EDIT_TOOL,
    (event) => {
      event.preventDefault()
      setActiveTool(activeTool === 'trim-edit' ? 'select' : 'trim-edit')
    },
    HOTKEY_OPTIONS,
    [activeTool, setActiveTool],
  )

  useHotkeys(
    hotkeys.RAZOR_TOOL,
    (event) => {
      event.preventDefault()
      setActiveTool(activeTool === 'razor' ? 'select' : 'razor')
    },
    HOTKEY_OPTIONS,
    [activeTool, setActiveTool],
  )

  useHotkeys(
    hotkeys.SPLIT_AT_CURSOR,
    (event) => {
      event.preventDefault()
      const { previewFrame, previewItemId, currentFrame } = usePlaybackStore.getState()
      const splitFrame = previewFrame ?? currentFrame
      const { items } = useItemsStore.getState()

      if (previewItemId) {
        const item = items.find((i) => i.id === previewItemId)
        if (item && splitFrame > item.from && splitFrame < item.from + item.durationInFrames) {
          void splitItem(item.id, splitFrame).then((res) => {
            if (res && callbacks.onSplit) {
              callbacks.onSplit()
            }
          })
        }
      }
    },
    HOTKEY_OPTIONS,
    [callbacks],
  )

  useHotkeys(
    hotkeys.RATE_STRETCH_TOOL,
    (event) => {
      event.preventDefault()
      setActiveTool(activeTool === 'rate-stretch' ? 'select' : 'rate-stretch')
    },
    HOTKEY_OPTIONS,
    [activeTool, setActiveTool],
  )

  useHotkeys(
    hotkeys.SLIP_TOOL,
    (event) => {
      event.preventDefault()
      setActiveTool(activeTool === 'slip' ? 'select' : 'slip')
    },
    { ...HOTKEY_OPTIONS, enabled: SLIP_SLIDE_TOOLS_ENABLED },
    [activeTool, setActiveTool],
  )

  useHotkeys(
    hotkeys.SLIDE_TOOL,
    (event) => {
      event.preventDefault()
      setActiveTool(activeTool === 'slide' ? 'select' : 'slide')
    },
    { ...HOTKEY_OPTIONS, enabled: SLIP_SLIDE_TOOLS_ENABLED },
    [activeTool, setActiveTool],
  )
}
