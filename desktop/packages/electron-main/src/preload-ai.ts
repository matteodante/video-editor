import type { IpcRenderer } from 'electron'
import type {
  AiBridge,
  MemoryReservation,
  ModelDownloadProgress,
  NativeTranscript,
  SongBeats,
  SourceSpan,
  TranscribeProgress,
  TranscribeRequest,
  TranscriptionModel,
} from '@editor/host-bridge'
import {
  AI_CANCEL_MODEL_DOWNLOAD_CHANNEL,
  AI_DOWNLOAD_MODEL_CHANNEL,
  AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL,
  AI_MODELS_CHANNEL,
  AI_PAUSES_CHANNEL,
  AI_REMOVE_MODEL_CHANNEL,
  AI_RESERVATION_CHANNEL,
  AI_SCENE_CUTS_CHANNEL,
  AI_SONG_BEATS_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
  type KeyedProgressEvent,
} from './channels'

/** Routes a channel's progress pushes to the callback of the request with the same key while that request runs. */
function keyedProgress<T>(ipcRenderer: IpcRenderer, channel: string) {
  const listeners = new Map<string, Set<(progress: T) => void>>()
  ipcRenderer.on(channel, (_e, event: KeyedProgressEvent<T>) => {
    for (const cb of listeners.get(String(event?.key)) ?? []) cb(event.progress)
  })
  return async <R>(key: string, onProgress: ((progress: T) => void) | undefined, run: () => Promise<R>): Promise<R> => {
    if (!onProgress) return run()
    const set = listeners.get(key) ?? new Set()
    set.add(onProgress)
    listeners.set(key, set)
    try {
      return await run()
    } finally {
      set.delete(onProgress)
      if (set.size === 0) listeners.delete(key)
    }
  }
}

/** The window's side of the engine's local models (`registerAiIpc` in `ai-host.ts` answers it). */
export function aiBridge(ipcRenderer: IpcRenderer): AiBridge {
  const withTranscribeProgress = keyedProgress<TranscribeProgress>(ipcRenderer, AI_TRANSCRIBE_PROGRESS_CHANNEL)
  const withDownloadProgress = keyedProgress<ModelDownloadProgress>(ipcRenderer, AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL)
  return {
    models: () => ipcRenderer.invoke(AI_MODELS_CHANNEL) as Promise<readonly TranscriptionModel[]>,
    downloadModel: (modelId: string, onProgress?: (progress: ModelDownloadProgress) => void) =>
      withDownloadProgress(
        modelId,
        onProgress,
        () => ipcRenderer.invoke(AI_DOWNLOAD_MODEL_CHANNEL, modelId) as Promise<void>,
      ),
    cancelModelDownload: (modelId: string) =>
      ipcRenderer.invoke(AI_CANCEL_MODEL_DOWNLOAD_CHANNEL, modelId) as Promise<void>,
    removeModel: (modelId: string) => ipcRenderer.invoke(AI_REMOVE_MODEL_CHANNEL, modelId) as Promise<boolean>,
    reservation: (modelId: string, seconds: number) =>
      ipcRenderer.invoke(AI_RESERVATION_CHANNEL, modelId, seconds) as Promise<MemoryReservation>,
    transcribe: (request: TranscribeRequest, onProgress?: (progress: TranscribeProgress) => void) =>
      withTranscribeProgress(
        request.jobId,
        onProgress,
        () => ipcRenderer.invoke(AI_TRANSCRIBE_CHANNEL, request) as Promise<NativeTranscript>,
      ),
    cancelTranscription: (jobId: string) =>
      ipcRenderer.invoke(AI_TRANSCRIBE_CANCEL_CHANNEL, jobId) as Promise<void>,
    pauses: (transcript: NativeTranscript, minGapSeconds: number, window?: SourceSpan) =>
      ipcRenderer.invoke(AI_PAUSES_CHANNEL, transcript, minGapSeconds, window) as Promise<readonly SourceSpan[]>,
    songBeats: (absPath: string) => ipcRenderer.invoke(AI_SONG_BEATS_CHANNEL, absPath) as Promise<SongBeats | null>,
    sceneCuts: (absPath: string) => ipcRenderer.invoke(AI_SCENE_CUTS_CHANNEL, absPath) as Promise<readonly number[]>,
  }
}
