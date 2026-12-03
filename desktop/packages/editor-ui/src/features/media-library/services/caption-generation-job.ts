import type { MediaTranscriptModel, MediaTranscriptQuantization } from '@/types/storage'
import { i18n } from '@/i18n'
import {
  isTranscriptionOutOfMemoryError,
  TRANSCRIPTION_OOM_HINT,
} from '@/shared/utils/transcription-cancellation'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { mediaTranscriptionService } from './media-transcription-service'
import { runMediaTranscriptionJob } from './media-transcription-runner'
import type { MediaLibraryNotification } from '../types'

export interface GenerateCaptionItemsOptions {
  model: MediaTranscriptModel
  quantization?: MediaTranscriptQuantization
  language?: string
  forceTranscription?: boolean
  replaceExisting?: boolean
  onSuccess?: () => void
  onError?: (error: unknown) => void
}

export async function generateCaptionItemsForClip(
  mediaId: string,
  clipId: string,
  options: GenerateCaptionItemsOptions,
): Promise<void> {
  const store = useMediaLibraryStore.getState()
  const { model, quantization, language, forceTranscription = false, replaceExisting = false } = options

  try {
    const existingTranscript = await mediaTranscriptionService.getTranscript(mediaId)
    const needsTranscription =
      forceTranscription || !existingTranscript || existingTranscript.model !== model

    if (needsTranscription) {
      const result = await runMediaTranscriptionJob(mediaId, { model, quantization, language })
      if (result.status === 'cancelled') {
        return
      }
    } else {
      store.setTranscriptStatus(mediaId, 'ready')
      store.clearTranscriptProgress(mediaId)
    }

    await mediaTranscriptionService.insertTranscriptAsCaptions(mediaId, {
      clipIds: [clipId],
      replaceExisting,
      selectUpdatedClips: true,
    })

    store.showNotification({
      type: 'success',
      message: i18n.t(
        replaceExisting
          ? 'timeline.captions.updatedFromTranscript'
          : 'timeline.captions.addedFromTranscript',
      ),
    })
    options.onSuccess?.()
  } catch (error) {
    store.showNotification({
      type: 'error',
      message: captionFailureMessage(error),
    })
    options.onError?.(error)
  }
}

function captionFailureMessage(error: unknown): MediaLibraryNotification['message'] {
  if (isTranscriptionOutOfMemoryError(error)) {
    return TRANSCRIPTION_OOM_HINT
  }
  return error instanceof Error
    ? error.message
    : i18n.t('timeline.captions.failedGenerateSegment')
}
