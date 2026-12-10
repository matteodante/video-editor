export const TRANSCRIPTION_CANCELLED_MESSAGE = 'Transcription cancelled'

/** A transcription someone cancelled, or whose model download or over-budget run the person declined. */
export class TranscriptionCancelledError extends Error {
  constructor() {
    super(TRANSCRIPTION_CANCELLED_MESSAGE)
    this.name = 'TranscriptionCancelledError'
  }
}

/** Whether a transcription ended because it was cancelled; any other failure, whatever its text, is not. */
export function isTranscriptionCancellationError(error: unknown): boolean {
  return error instanceof TranscriptionCancelledError
}
