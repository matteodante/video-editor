/**
 * Where a transcription job is, as the engine reports it: queued behind other jobs, reading the
 * media's audio, loading the speech model, then transcribing (the only stage with a measured
 * fraction).
 */
export type TranscriptionProgressStage = 'queued' | 'decoding' | 'preparing' | 'transcribing'

export interface TranscriptionProgressSnapshot {
  stage: TranscriptionProgressStage
  progress: number
  indeterminate?: boolean
}

function clampProgress(progress: number): number {
  return Math.max(0, Math.min(1, progress))
}

export function isIndeterminateTranscriptionProgress(
  snapshot: TranscriptionProgressSnapshot,
): boolean {
  return snapshot.stage !== 'transcribing' || snapshot.indeterminate === true
}

/** The job's share done, 0 to 1: reading audio and loading the model are quick next to transcribing. */
export function getTranscriptionOverallProgress(snapshot: TranscriptionProgressSnapshot): number {
  const progress = clampProgress(snapshot.progress)
  switch (snapshot.stage) {
    case 'queued':
      return 0
    case 'decoding':
      return progress * 0.05
    case 'preparing':
      return 0.05 + progress * 0.05
    case 'transcribing':
      return 0.1 + progress * 0.9
  }
}

/** The later of two reports for the same job, so a late poll never moves the bar back. */
export function mergeTranscriptionProgress(
  previous: TranscriptionProgressSnapshot | undefined,
  next: TranscriptionProgressSnapshot,
): TranscriptionProgressSnapshot {
  const normalized = { ...next, progress: clampProgress(next.progress) }
  if (!previous || previous.stage === 'queued') return normalized
  return getTranscriptionOverallProgress(normalized) >= getTranscriptionOverallProgress(previous)
    ? normalized
    : previous
}
