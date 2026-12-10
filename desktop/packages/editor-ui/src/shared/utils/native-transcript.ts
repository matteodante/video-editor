import type { NativeTranscript, SourceSpan } from '@editor/host-bridge'
import { parseOverBudget } from '@editor/host-bridge'
import type { MediaTranscript } from '@/types/storage'

/** A stored transcript as the engine reads it: segments, word timings and measured silences, in source seconds. */
export function toNativeTranscript(transcript: MediaTranscript): NativeTranscript {
  return {
    ...(transcript.language ? { language: transcript.language } : {}),
    segments: transcript.segments.map((segment) => ({
      text: segment.text,
      start: segment.start,
      end: segment.end,
      words: (segment.words ?? []).map((word) => ({
        text: word.text,
        start: word.start,
        end: word.end,
        ...(typeof word.confidence === 'number' ? { confidence: word.confidence } : {}),
      })),
    })),
    ...(transcript.silences ? { silences: transcript.silences.map(({ start, end }) => ({ start, end })) } : {}),
  }
}

/**
 * The transcript's pauses of at least `minGapSeconds`, as the engine cuts them: the quiet part of each gap between
 * words (the whole gap for a transcript without measured silences), and before the first and after the last word
 * inside `clipSpan`, the source span a clip plays, when given. Source seconds.
 */
export async function transcriptPauses(
  transcript: MediaTranscript,
  minGapSeconds: number,
  clipSpan?: SourceSpan,
): Promise<SourceSpan[]> {
  const ai = globalThis.window?.editorHost?.ai
  if (!ai) throw new Error('Transcript pauses need the desktop engine')
  return [...(await ai.pauses(toNativeTranscript(transcript), minGapSeconds, clipSpan))]
}

export type TranscriptionFailure =
  | { readonly kind: 'cancelled' }
  | { readonly kind: 'model-missing' }
  | { readonly kind: 'download-cancelled' }
  | { readonly kind: 'checksum-mismatch' }
  | { readonly kind: 'runtime-missing' }
  | { readonly kind: 'over-budget'; readonly neededBytes: number; readonly budgetBytes: number }
  | { readonly kind: 'other'; readonly message: string }

/** What a rejected transcription, model download or engine call means for the user. */
export function classifyTranscriptionError(error: unknown): TranscriptionFailure {
  const reservation = parseOverBudget(error)
  if (reservation) return { kind: 'over-budget', ...reservation }
  const message = error instanceof Error ? error.message : String(error)
  if (message.includes('model download cancelled')) return { kind: 'download-cancelled' }
  if (/\bcancelled\b/i.test(message)) return { kind: 'cancelled' }
  if (message.includes('model missing:')) return { kind: 'model-missing' }
  if (message.includes('checksum mismatch')) return { kind: 'checksum-mismatch' }
  if (message.includes('inference runtime missing')) return { kind: 'runtime-missing' }
  return { kind: 'other', message }
}
