import { formatBytes } from './format-utils'

export type TranscriptionProgressStage =
  | 'queued'
  | 'downloading'
  | 'preparing'
  | 'decoding'
  | 'transcribing'

export interface TranscriptionProgressSnapshot {
  stage: TranscriptionProgressStage
  progress: number
  receivedBytes?: number
  totalBytes?: number
  fromCache?: boolean
  indeterminate?: boolean
  restarted?: boolean
}

function clampProgress(progress: number): number {
  return Math.max(0, Math.min(1, progress))
}

export function isIndeterminateTranscriptionProgress(
  snapshot: TranscriptionProgressSnapshot,
): boolean {
  return snapshot.stage === 'preparing' || snapshot.indeterminate === true
}

function isModelStage(stage: TranscriptionProgressStage): boolean {
  return stage === 'downloading' || stage === 'preparing'
}

function isModelComplete(snapshot: TranscriptionProgressSnapshot): boolean {
  return snapshot.stage === 'preparing' && clampProgress(snapshot.progress) >= 1
}

export function getTranscriptionOverallProgress(snapshot: TranscriptionProgressSnapshot): number {
  const normalizedProgress = clampProgress(snapshot.progress)

  switch (snapshot.stage) {
    case 'queued':
      return 0
    case 'downloading':
      return normalizedProgress * 0.6
    case 'preparing':
      return 0.6 + normalizedProgress * 0.15
    case 'decoding':
      return 0.75 + normalizedProgress * 0.05
    case 'transcribing':
      return 0.8 + normalizedProgress * 0.2
  }
}

export function getTranscriptionOverallPercent(snapshot: TranscriptionProgressSnapshot): number {
  return getTranscriptionOverallProgress(snapshot) * 100
}

export function mergeTranscriptionProgress(
  previous: TranscriptionProgressSnapshot | undefined,
  next: TranscriptionProgressSnapshot,
): TranscriptionProgressSnapshot {
  const normalizedNext = {
    ...next,
    progress: clampProgress(next.progress),
  } satisfies TranscriptionProgressSnapshot

  if (!previous || previous.stage === 'queued') {
    return normalizedNext
  }

  const nextIsModel = isModelStage(normalizedNext.stage)
  const previousIsModel = isModelStage(previous.stage)

  if (nextIsModel === previousIsModel) {
    if (
      normalizedNext.stage === 'downloading' &&
      normalizedNext.restarted &&
      previous.stage === 'preparing' &&
      !isModelComplete(previous)
    ) {
      return normalizedNext
    }
    return getTranscriptionOverallProgress(normalizedNext) >=
      getTranscriptionOverallProgress(previous)
      ? normalizedNext
      : previous
  }

  if (nextIsModel) {
    return isModelComplete(normalizedNext) ? previous : normalizedNext
  }

  return isModelComplete(previous) ? normalizedNext : previous
}

export function getTranscriptionStageLabel(stage: TranscriptionProgressStage): string {
  switch (stage) {
    case 'queued':
      return 'Queued'
    case 'downloading':
      return 'Downloading model'
    case 'preparing':
      return 'Preparing model'
    case 'decoding':
      return 'Preparing audio'
    case 'transcribing':
      return 'Transcribing'
  }
}

export function getTranscriptionProgressLabel(snapshot: TranscriptionProgressSnapshot): string {
  if (snapshot.stage === 'downloading' && snapshot.fromCache) {
    return 'Loading cached model'
  }
  return getTranscriptionStageLabel(snapshot.stage)
}

export function getTranscriptionProgressDetail(
  snapshot: TranscriptionProgressSnapshot,
): string | null {
  switch (snapshot.stage) {
    case 'downloading': {
      const { receivedBytes, totalBytes } = snapshot
      if (receivedBytes == null || !totalBytes) return null
      return `${formatBytes(receivedBytes)} of ${formatBytes(totalBytes)}`
    }
    case 'preparing':
      return 'Optimizing for your hardware'
    default:
      return null
  }
}
