import { useHotkeys } from 'react-hotkeys-hook'
import { useItemsStore } from '../../stores/items-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import { useSessionStore } from '../../stores/session-store'
import { notifyRefusedChange } from '../../stores/session-refusal'
import { toggleSnap } from '../../stores/actions'
import { useZoomStore, getZoomTo100Handler } from '../../stores/zoom-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { storePendingDrafts } from '@/shared/ui/property-controls'
import type { TimelineShortcutCallbacks } from '../use-timeline-shortcuts'
import { useResolvedHotkeys, useSettingsStore } from '@/features/timeline/deps/settings'

export function useUIShortcuts(callbacks: TimelineShortcutCallbacks) {
  const hotkeys = useResolvedHotkeys()
  const zoomIn = useZoomStore((s) => s.zoomIn)
  const zoomOut = useZoomStore((s) => s.zoomOut)

  useHotkeys(
    hotkeys.UNDO,
    (event) => {
      event.preventDefault()
      // Undo works on stored steps, so what is being typed must be one first.
      storePendingDrafts()
      void useSessionStore.getState().undo().catch(notifyRefusedChange)
      if (callbacks.onUndo) {
        callbacks.onUndo()
      }
    },
    {
      ...HOTKEY_OPTIONS,
      enableOnFormTags: true,
    },
    [callbacks],
  )

  useHotkeys(
    hotkeys.REDO,
    (event) => {
      event.preventDefault()
      storePendingDrafts()
      void useSessionStore.getState().redo().catch(notifyRefusedChange)
      if (callbacks.onRedo) {
        callbacks.onRedo()
      }
    },
    {
      ...HOTKEY_OPTIONS,
      enableOnFormTags: true,
    },
    [callbacks],
  )

  useHotkeys(
    hotkeys.TOGGLE_SNAP,
    (event) => {
      event.preventDefault()
      toggleSnap()
    },
    HOTKEY_OPTIONS,
    [toggleSnap],
  )

  useHotkeys(
    hotkeys.TOGGLE_CANVAS_SNAP,
    (event) => {
      event.preventDefault()
      const s = useSettingsStore.getState()
      s.setSetting('canvasSnapEnabled', !s.canvasSnapEnabled)
    },
    HOTKEY_OPTIONS,
    [],
  )

  const zoomHotkeyOptions = { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } }

  useHotkeys(
    hotkeys.ZOOM_IN,
    (event) => {
      event.preventDefault()
      zoomIn()
    },
    zoomHotkeyOptions,
    [zoomIn],
  )

  useHotkeys(
    hotkeys.ZOOM_OUT,
    (event) => {
      event.preventDefault()
      zoomOut()
    },
    zoomHotkeyOptions,
    [zoomOut],
  )

  useHotkeys(
    hotkeys.ZOOM_TO_FIT,
    (event) => {
      event.preventDefault()
      if (callbacks.onZoomToFit) {
        callbacks.onZoomToFit()
        return
      }
      const container = document.querySelector('.timeline-container')
      if (!container) return

      const fps = useTimelineSettingsStore.getState().fps
      const items = useItemsStore.getState().items
      const containerWidth = container.clientWidth

      const contentDuration = Math.max(
        10,
        items.reduce((max, item) => {
          const itemEnd = (item.from + item.durationInFrames) / fps
          return Math.max(max, itemEnd)
        }, 0),
      )

      useZoomStore.getState().zoomToFit(containerWidth, contentDuration)

      ;(container as HTMLElement).scrollLeft = 0
    },
    HOTKEY_OPTIONS,
    [callbacks],
  )

  useHotkeys(
    hotkeys.ZOOM_TO_100,
    (event) => {
      event.preventDefault()
      const { currentFrame, previewFrame } = usePlaybackStore.getState()
      const targetFrame = previewFrame ?? currentFrame

      const handler = getZoomTo100Handler()
      if (handler) {
        handler(targetFrame)
      }
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    hotkeys.ZOOM_TO_100_ALT,
    (event) => {
      event.preventDefault()
      const { currentFrame, previewFrame } = usePlaybackStore.getState()
      const targetFrame = previewFrame ?? currentFrame

      const handler = getZoomTo100Handler()
      if (handler) {
        handler(targetFrame)
      }
    },
    zoomHotkeyOptions,
    [],
  )
}
