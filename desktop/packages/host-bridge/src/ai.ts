/** A speech-to-text model the native engine offers (pinned files, SHA-256 checked on install). */
export interface TranscriptionModel {
  readonly readOnly?: boolean
  readonly id: string
  readonly label: string
  readonly licence: string
  readonly installed: boolean
  /** Bytes of every file of the model (the download size). */
  readonly downloadBytes: number
  /** Bytes of the files already installed. */
  readonly installedBytes: number
}

export interface ModelDownloadProgress {
  readonly modelId: string
  readonly receivedBytes: number
  readonly totalBytes: number
}

export interface TranscribeRequest {
  readonly jobId: string
  readonly absPath: string
  readonly modelId: string
  /** ISO 639-1 code; `undefined` or `'auto'` detects the language from the first 30 s. */
  readonly language?: string
  /** Transcribe although the memory budget cannot grant the reservation (the user chose to proceed). */
  readonly allowOverBudget?: boolean
}

export interface TranscribeProgress {
  readonly stage: 'decoding' | 'loading' | 'transcribing'
  /** Fraction of the transcribing stage, 0 to 1. */
  readonly progress: number
}

/** A span of source media time in seconds. */
export interface SourceSpan {
  readonly start: number
  readonly end: number
}

export interface NativeTranscriptWord {
  readonly text: string
  readonly start: number
  readonly end: number
  readonly confidence?: number
}

export interface NativeTranscriptSegment {
  readonly text: string
  readonly start: number
  readonly end: number
  readonly words: readonly NativeTranscriptWord[]
}

/** The engine's transcript of a media file; every time is seconds of source media. */
export interface NativeTranscript {
  readonly language?: string
  readonly segments: readonly NativeTranscriptSegment[]
  /** Stretches where the audio is quiet, measured when the file was transcribed. */
  readonly silences?: readonly SourceSpan[]
}

/** Memory a transcription reserves and the budget that grants it, in bytes. */
export interface MemoryReservation {
  readonly neededBytes: number
  readonly budgetBytes: number
}

/**
 * The reservation carried by a `transcribe` rejection when the memory budget cannot grant it (the engine fails with
 * `over budget: {"neededBytes":..,"budgetBytes":..}`), or `null` for any other error.
 */
export function parseOverBudget(error: unknown): MemoryReservation | null {
  const message = error instanceof Error ? error.message : String(error)
  const match = /over budget: (\{[^}]*\})/.exec(message)
  if (!match) return null
  try {
    const parsed = JSON.parse(match[1]!) as Partial<MemoryReservation>
    return typeof parsed.neededBytes === 'number' && typeof parsed.budgetBytes === 'number'
      ? { neededBytes: parsed.neededBytes, budgetBytes: parsed.budgetBytes }
      : null
  } catch {
    return null
  }
}

/** The beats and bars of a song, in seconds of its media (the engine's `SongBeats`). */
export interface SongBeats {
  readonly bpm: number
  readonly beatsPerBar: number
  readonly beatSeconds: number
  readonly firstDownbeatSeconds: number
  /** Lead of the beat the bar starts on over the next likely one, 0 to 1. */
  readonly downbeatConfidence: number
  /** The furthest the song strays from a steady grid. */
  readonly driftSeconds: number
  readonly steady: boolean
  readonly beats: readonly number[]
  readonly bars: readonly number[]
  /** Relative onset strength (0 to 1) of each beat in `beats`. */
  readonly strengths?: readonly number[]
}

/** Speech to text, beats and scene cuts in the native engine. Nothing here touches the network except `downloadModel`. */
export interface AiBridge {
  models(): Promise<readonly TranscriptionModel[]>
  /** Downloads the model's pinned files, verifies each SHA-256 and installs it; refuses (and deletes) a mismatch. */
  downloadModel(modelId: string, onProgress?: (progress: ModelDownloadProgress) => void): Promise<void>
  cancelModelDownload(modelId: string): Promise<void>
  removeModel(modelId: string): Promise<boolean>
  /** What transcribing `seconds` of audio with the model would reserve, and the budget's grant. */
  reservation(modelId: string, seconds: number): Promise<MemoryReservation>
  /**
   * Rejects with a message containing `cancelled` after `cancelTranscription(jobId)`, `model missing` when the model
   * is not installed, and `over budget: {...}` (see `parseOverBudget`) when the budget cannot grant the reservation.
   */
  transcribe(request: TranscribeRequest, onProgress?: (progress: TranscribeProgress) => void): Promise<NativeTranscript>
  cancelTranscription(jobId: string): Promise<void>
  /**
   * The transcript's pauses of at least `minGapSeconds`: the quiet part of each gap between words (the whole gap when
   * the transcript has no measured `silences`), and before the first and after the last word inside `window`, the
   * source span a clip plays, when given. Source seconds; the engine's `Transcript::pauses`.
   */
  pauses(transcript: NativeTranscript, minGapSeconds: number, window?: SourceSpan): Promise<readonly SourceSpan[]>
  /** The beats and bars of a media file, found by the model the app ships with; `null` when it has no beat. */
  songBeats(absPath: string): Promise<SongBeats | null>
  /** The hard cuts of a video file, each the time in seconds of the first picture after it (the engine's `scenes`). */
  sceneCuts(absPath: string): Promise<readonly number[]>
}
