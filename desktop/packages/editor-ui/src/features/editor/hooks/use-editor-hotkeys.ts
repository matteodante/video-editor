import { useHotkeys } from 'react-hotkeys-hook'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { useResolvedHotkeys } from '@/features/editor/deps/settings'
import { useEditorStore } from '@/shared/state/editor'

import { useSceneBrowserStore } from '@/features/editor/deps/scene-browser'

interface EditorHotkeyCallbacks {
  onSave?: () => void
  onExport?: () => void
}

export function useEditorHotkeys(callbacks: EditorHotkeyCallbacks = {}) {
  const hotkeys = useResolvedHotkeys()

  useHotkeys(
    hotkeys.SAVE,
    (event) => {
      event.preventDefault()
      if (callbacks.onSave) {
        // A field keeps what was typed until it loses the focus; the save must include it.
        const field = document.activeElement
        if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) field.blur()
        void Promise.resolve(callbacks.onSave()).catch(() => {})
      }
    },
    { ...HOTKEY_OPTIONS, enableOnFormTags: true },
    [callbacks.onSave],
  )

  useHotkeys(
    hotkeys.EXPORT,
    (event) => {
      event.preventDefault()
      if (callbacks.onExport) {
        callbacks.onExport()
      }
    },
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [callbacks.onExport],
  )

  useHotkeys(
    hotkeys.OPEN_SCENE_BROWSER,
    (event) => {
      event.preventDefault()
      useSceneBrowserStore.getState().openBrowser({ focus: true })
    },
    { ...HOTKEY_OPTIONS, eventListenerOptions: { capture: true } },
    [],
  )

  useHotkeys(
    hotkeys.WORKSPACE_EDIT,
    (event) => {
      event.preventDefault()
      useEditorStore.getState().setWorkspace('edit')
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    hotkeys.WORKSPACE_COLOR,
    (event) => {
      event.preventDefault()
      useEditorStore.getState().setWorkspace('color')
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    hotkeys.WORKSPACE_ANIMATE,
    (event) => {
      event.preventDefault()
      useEditorStore.getState().setWorkspace('motion')
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    hotkeys.WORKSPACE_AUDIO,
    (event) => {
      event.preventDefault()
      useEditorStore.getState().setWorkspace('audio')
    },
    HOTKEY_OPTIONS,
    [],
  )
}
