import type { MediaTranscriptModel } from '@/types/storage'
import { LEGACY_TRANSCRIPTION_MODEL_LABELS } from '@/shared/utils/whisper-settings'

const NATIVE_MODEL_LABELS: Readonly<Record<string, string>> = {
  'whisper-base': 'Whisper Base',
}

/** The name of the model a transcript was made with, including the browser models of earlier versions. */
export function getMediaTranscriptionModelLabel(model: MediaTranscriptModel): string {
  return NATIVE_MODEL_LABELS[model] ?? LEGACY_TRANSCRIPTION_MODEL_LABELS[model] ?? model
}
