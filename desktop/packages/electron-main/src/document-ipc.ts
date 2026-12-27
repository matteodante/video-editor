import type { IpcMain, IpcRenderer } from 'electron'
import type { DocumentPush } from '@editor/host-bridge'
import {
  DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL,
  DOCUMENT_PATCH_CHANNEL,
  DOCUMENT_PREVIEW_COMMAND_CHANNEL,
  DOCUMENT_SNAPSHOT_CHANNEL,
  type DocumentCommand,
  type PreviewCommandRequest,
} from './channels'
import { authorize, type OperationPolicy } from './operation-policy'

/** The part of `EngineHost` the document channels drive. */
export interface DocumentHost {
  documentSnapshot(text: string, revision: number, media?: Record<string, string>): void
  documentPatch(text: string, revision: number, media?: Record<string, string>): void
  previewCommand(commandJson: string, compositionId?: string): void
  clearPreviewPatch(compositionId?: string): void
}

export function registerDocumentIpc(
  ipcMain: Pick<IpcMain, 'on'>,
  getHost: () => DocumentHost | null,
  mergeMedia: (media?: Record<string, string>) => Record<string, string>,
  policy?: OperationPolicy,
): void {
  const runEdit = (fn: () => void) => {
    if (!policy?.authorizeOperation) {
      fn()
      return
    }
    void authorize(policy, 'edit').then(fn, () => {})
  }
  ipcMain.on(DOCUMENT_SNAPSHOT_CHANNEL, (_e, c: DocumentCommand) =>
    runEdit(() => getHost()?.documentSnapshot(c.text, c.revision, mergeMedia(c.media))),
  )
  ipcMain.on(DOCUMENT_PATCH_CHANNEL, (_e, c: DocumentCommand) =>
    runEdit(() => getHost()?.documentPatch(c.text, c.revision, mergeMedia(c.media))),
  )
  ipcMain.on(DOCUMENT_PREVIEW_COMMAND_CHANNEL, (_e, c: PreviewCommandRequest) =>
    runEdit(() => getHost()?.previewCommand(c.commandJson, c.compositionId)),
  )
  ipcMain.on(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL, (_e, compositionId?: string | null) =>
    getHost()?.clearPreviewPatch(compositionId ?? undefined),
  )
}

/** The window's side of the same channels. */
export function documentBridge(ipc: Pick<IpcRenderer, 'send'>): DocumentPush {
  return {
    snapshot: (text, revision, media) =>
      ipc.send(DOCUMENT_SNAPSHOT_CHANNEL, { text, revision, media } satisfies DocumentCommand),
    patch: (text, revision, media) =>
      ipc.send(DOCUMENT_PATCH_CHANNEL, { text, revision, media } satisfies DocumentCommand),
    previewCommand: (command, compositionId) =>
      ipc.send(DOCUMENT_PREVIEW_COMMAND_CHANNEL, {
        commandJson: JSON.stringify(command),
        compositionId,
      } satisfies PreviewCommandRequest),
    clearPreviewPatch: (compositionId) => ipc.send(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL, compositionId ?? null),
  }
}
