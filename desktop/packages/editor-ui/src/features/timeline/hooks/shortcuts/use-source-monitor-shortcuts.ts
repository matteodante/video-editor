import { useHotkeys } from 'react-hotkeys-hook'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { useEditorStore } from '@/shared/state/editor'
import {
  performInsertEdit,
  performOverwriteEdit,
  type SourceEditFit,
} from '../../stores/actions/source-edit-actions'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'

function sourceEditHandler(edit: (fit: SourceEditFit) => Promise<void>, fit: SourceEditFit) {
  return (event: KeyboardEvent) => {
    event.preventDefault()
    if (!useEditorStore.getState().sourcePreviewMediaId) return
    void edit(fit)
  }
}

export function useSourceMonitorShortcuts() {
  const hotkeys = useResolvedHotkeys()

  useHotkeys(hotkeys.INSERT_EDIT, sourceEditHandler(performInsertEdit, 'trim'), HOTKEY_OPTIONS, [])
  useHotkeys(
    hotkeys.OVERWRITE_EDIT,
    sourceEditHandler(performOverwriteEdit, 'trim'),
    HOTKEY_OPTIONS,
    [],
  )
  useHotkeys(
    hotkeys.INSERT_EDIT_FIT_TO_FILL,
    sourceEditHandler(performInsertEdit, 'fitToFill'),
    HOTKEY_OPTIONS,
    [],
  )
  useHotkeys(
    hotkeys.OVERWRITE_EDIT_FIT_TO_FILL,
    sourceEditHandler(performOverwriteEdit, 'fitToFill'),
    HOTKEY_OPTIONS,
    [],
  )
}
