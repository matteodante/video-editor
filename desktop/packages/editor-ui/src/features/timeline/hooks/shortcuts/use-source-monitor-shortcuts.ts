import { useHotkeys } from 'react-hotkeys-hook'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { useEditorStore } from '@/shared/state/editor'
import { performInsertEdit, performOverwriteEdit } from '../../stores/actions/source-edit-actions'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'

export function useSourceMonitorShortcuts() {
  const hotkeys = useResolvedHotkeys()

  useHotkeys(
    hotkeys.INSERT_EDIT,
    (event) => {
      event.preventDefault()
      const sourceMediaId = useEditorStore.getState().sourcePreviewMediaId
      if (!sourceMediaId) return
      performInsertEdit()
    },
    HOTKEY_OPTIONS,
    [],
  )

  useHotkeys(
    hotkeys.OVERWRITE_EDIT,
    (event) => {
      event.preventDefault()
      const sourceMediaId = useEditorStore.getState().sourcePreviewMediaId
      if (!sourceMediaId) return
      performOverwriteEdit()
    },
    HOTKEY_OPTIONS,
    [],
  )
}
