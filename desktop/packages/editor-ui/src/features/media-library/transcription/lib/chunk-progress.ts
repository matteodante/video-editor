import type { PCMChunk, TranscribeProgress } from '../types'

const SAMPLE_RATE = 16_000

export function getChunkStartProgress(chunk: PCMChunk): number | null {
  if (!(chunk.totalDuration > 0)) return null
  return Math.min(chunk.timestamp / chunk.totalDuration, 1)
}

export function getChunkEndProgress(chunk: PCMChunk): number | null {
  if (!(chunk.totalDuration > 0)) return null
  const endSeconds = chunk.timestamp + chunk.samples.length / SAMPLE_RATE
  return Math.min(endSeconds / chunk.totalDuration, 1)
}

export function getChunkCompletionProgress(chunk: PCMChunk): number | null {
  if (chunk.final) return 1
  return getChunkEndProgress(chunk)
}

export function transcribingProgressEvent(chunk: PCMChunk): TranscribeProgress {
  const progress = getChunkCompletionProgress(chunk)
  if (progress !== null) return { stage: 'transcribing', progress }
  return { stage: 'transcribing', progress: 0, indeterminate: true }
}
