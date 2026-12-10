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

const OOM_PATTERNS = [
  /out of memory/i,
  /\boom\b/i,
  /insufficient memory/i,
  /allocation failed/i,
  /failed to allocate/i,
  /cannot allocate/i,
  /memory allocation/i,
]

export function isTranscriptionOutOfMemoryError(error: unknown): boolean {
  if (error instanceof RangeError) return true
  const message = error instanceof Error ? `${error.message} ${error.name}` : String(error)
  return OOM_PATTERNS.some((pattern) => pattern.test(message))
}

export const TRANSCRIPTION_OOM_HINT =
  'Transcription ran out of memory. Close other apps or projects to free memory, then try again.'
