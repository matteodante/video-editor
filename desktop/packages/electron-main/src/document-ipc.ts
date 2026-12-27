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
  if (!policy?.authorizeOperation) {
    ipcMain.on(DOCUMENT_SNAPSHOT_CHANNEL, (_e, c: DocumentCommand) => {
      getHost()?.documentSnapshot(c.text, c.revision, mergeMedia(c.media))
    })
    ipcMain.on(DOCUMENT_PATCH_CHANNEL, (_e, c: DocumentCommand) => {
      getHost()?.documentPatch(c.text, c.revision, mergeMedia(c.media))
    })
    ipcMain.on(DOCUMENT_PREVIEW_COMMAND_CHANNEL, (_e, c: PreviewCommandRequest) => {
      getHost()?.previewCommand(c.commandJson, c.compositionId)
    })
    ipcMain.on(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL, (_e, compositionId?: string | null) => {
      getHost()?.clearPreviewPatch(compositionId ?? undefined)
    })
    return
  }

  // Keep at most one edit authorization in flight during high-frequency drags.
  // `documentPatch` is incremental, so valid patches stay queued in FIFO order behind the
  // latest snapshot; `previewCommand` is full-gesture replacement, so latest wins.
  // `clearPreviewPatch` clears preview state globally on the single playback viewport
  // (both `EngineHost.patchesSinceSnapshot` and worker `pendingPreview`), so it runs
  // synchronously and invalidates any earlier buffered patches and preview commands.
  let authInFlight = false
  let clearGeneration = 0
  let pendingSnapshot: DocumentCommand | null = null
  let pendingPatches: Array<{ command: DocumentCommand; generation: number }> = []
  let pendingPreview: { request: PreviewCommandRequest; generation: number } | null = null

  const hasPending = () =>
    pendingSnapshot !== null || pendingPatches.length > 0 || pendingPreview !== null

  const clearAllPending = () => {
    pendingSnapshot = null
    pendingPatches = []
    pendingPreview = null
  }

  const flushPending = () => {
    const host = getHost()
    const snapshot = pendingSnapshot
    const patches = pendingPatches
    const preview = pendingPreview
    const activeGeneration = clearGeneration
    clearAllPending()
    if (!host) return
    if (snapshot) {
      host.documentSnapshot(snapshot.text, snapshot.revision, mergeMedia(snapshot.media))
    }
    for (const entry of patches) {
      if (entry.generation === activeGeneration) {
        host.documentPatch(entry.command.text, entry.command.revision, mergeMedia(entry.command.media))
      }
    }
    if (preview && preview.generation === activeGeneration) {
      host.previewCommand(preview.request.commandJson, preview.request.compositionId)
    }
  }

  const scheduleAuth = () => {
    if (authInFlight || !hasPending()) return
    authInFlight = true
    void authorize(policy, 'edit').then(
      () => {
        try {
          flushPending()
        } finally {
          authInFlight = false
          if (hasPending()) scheduleAuth()
        }
      },
      () => {
        authInFlight = false
        clearAllPending()
      },
    )
  }

  ipcMain.on(DOCUMENT_SNAPSHOT_CHANNEL, (_e, c: DocumentCommand) => {
    pendingSnapshot = c
    pendingPatches = []
    pendingPreview = null
    scheduleAuth()
  })
  ipcMain.on(DOCUMENT_PATCH_CHANNEL, (_e, c: DocumentCommand) => {
    pendingPatches.push({ command: c, generation: clearGeneration })
    pendingPreview = null
    scheduleAuth()
  })
  ipcMain.on(DOCUMENT_PREVIEW_COMMAND_CHANNEL, (_e, c: PreviewCommandRequest) => {
    pendingPreview = { request: c, generation: clearGeneration }
    scheduleAuth()
  })
  ipcMain.on(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL, (_e, compositionId?: string | null) => {
    clearGeneration += 1
    pendingPatches = []
    pendingPreview = null
    getHost()?.clearPreviewPatch(compositionId ?? undefined)
  })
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
