import type { EditorCommand } from '@editor/host-bridge'
import { dropSceneEdit, showSceneEdit, storeSceneEdit } from '@/features/editor/deps/preview'

/** One value conversion for the held preview and the single edit on release. */
export function sceneNumber(change: (value: number, preview?: boolean) => void) {
  return {
    onCommit: (value: number) => change(value),
    onLiveChange: (value: number) => change(value, true),
    onCancel: dropSceneEdit,
  }
}

export function applySceneCommand(
  command: EditorCommand | null,
  compositionId: string | null,
  preview: boolean,
  store: (command: EditorCommand) => void,
): void {
  if (!command) return dropSceneEdit()
  const edit = { commands: [command], store: () => store(command) }
  if (preview) showSceneEdit(edit, compositionId)
  else storeSceneEdit(edit)
}
