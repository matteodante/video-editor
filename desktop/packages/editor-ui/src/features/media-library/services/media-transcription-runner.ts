import type {
  MediaTranscript,
  MediaTranscriptModel,
  MediaTranscriptQuantization,
} from '@/types/storage'
import { isTranscriptionCancellationError } from '@/shared/utils/transcription-cancellation'
import type { TranscriptionProgressSnapshot } from '@/shared/utils/transcription-progress'
import type { MediaTranscriptStatus } from '../types'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { mediaTranscriptionService } from './media-transcription-service'

type QueueState = 'queued' | 'running'

export interface RunMediaTranscriptionJobOptions {
  /** An id from `AiBridge.models()`; a legacy or absent id runs the model the engine offers. */
  model?: MediaTranscriptModel
  /** Ignored: the native engine has no precision choice. Accepted for callers that still pass it on. */
  quantization?: MediaTranscriptQuantization
  language?: string
  updateProgress?: boolean
  onProgress?: (progress: TranscriptionProgressSnapshot) => void
  onQueueStatusChange?: (state: QueueState) => void
  /** Never called: the native engine runs the model it was asked for. Accepted for callers that still pass it. */
  onModelFallback?: (from: MediaTranscriptModel, to: MediaTranscriptModel) => void
}

export type MediaTranscriptionJobResult =
  | { status: 'completed'; transcript: MediaTranscript }
  | { status: 'cancelled' }

function setInitialTranscriptionState(mediaId: string): void {
  const store = useMediaLibraryStore.getState()
  store.setTranscriptStatus(mediaId, 'queued')
  store.setTranscriptProgress(mediaId, { stage: 'queued', progress: 0 })
}

/** Writes each snapshot to the store; a new stage replaces the last one instead of merging with it. */
function createProgressHandler(
  mediaId: string,
  updateProgress: boolean,
  onProgress: RunMediaTranscriptionJobOptions['onProgress'],
): (progress: TranscriptionProgressSnapshot) => void {
  let lastStage: string | null = null
  let lastPercent = -1

  return (progress) => {
    onProgress?.(progress)
    if (!updateProgress) return

    const percent = Math.floor(progress.progress * 100)
    if (progress.stage === lastStage && percent <= lastPercent) {
      return
    }

    const store = useMediaLibraryStore.getState()
    if (progress.stage !== lastStage) store.clearTranscriptProgress(mediaId)
    lastStage = progress.stage
    lastPercent = percent
    store.setTranscriptProgress(mediaId, progress)
  }
}

function createQueueStatusHandler(
  mediaId: string,
  onQueueStatusChange: ((state: QueueState) => void) | undefined,
): (state: QueueState) => void {
  return (state) => {
    onQueueStatusChange?.(state)
    const store = useMediaLibraryStore.getState()
    store.setTranscriptStatus(mediaId, state === 'queued' ? 'queued' : 'transcribing')
    if (state === 'queued') {
      store.setTranscriptProgress(mediaId, { stage: 'queued', progress: 0 })
    }
  }
}

/**
 * Transcribes a media file through the native engine and keeps the media library's status and progress current.
 * Resolves `cancelled` when someone stops the job or declines a prompt it raised (model download, memory budget);
 * throws an Error whose message is ready to show for every other failure.
 */
export async function runMediaTranscriptionJob(
  mediaId: string,
  options: RunMediaTranscriptionJobOptions = {},
): Promise<MediaTranscriptionJobResult> {
  const store = useMediaLibraryStore.getState()
  const previousStatus: MediaTranscriptStatus = store.transcriptStatus.get(mediaId) ?? 'idle'
  const updateProgress = options.updateProgress ?? true

  setInitialTranscriptionState(mediaId)

  try {
    const transcript = await mediaTranscriptionService.transcribeMedia(mediaId, {
      model: options.model,
      language: options.language || undefined,
      onQueueStatusChange: createQueueStatusHandler(mediaId, options.onQueueStatusChange),
      onProgress: createProgressHandler(mediaId, updateProgress, options.onProgress),
    })

    useMediaLibraryStore.getState().setTranscriptStatus(mediaId, 'ready')
    useMediaLibraryStore.getState().clearTranscriptProgress(mediaId)
    return { status: 'completed', transcript }
  } catch (error) {
    const latestStore = useMediaLibraryStore.getState()
    if (isTranscriptionCancellationError(error)) {
      latestStore.setTranscriptStatus(mediaId, previousStatus)
      latestStore.clearTranscriptProgress(mediaId)
      return { status: 'cancelled' }
    }

    latestStore.setTranscriptStatus(mediaId, previousStatus === 'ready' ? 'ready' : 'error')
    latestStore.clearTranscriptProgress(mediaId)
    throw error
  }
}

export function cancelMediaTranscriptionJob(mediaId: string): boolean {
  return mediaTranscriptionService.cancelTranscription(mediaId)
}
