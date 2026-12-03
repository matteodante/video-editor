const LARGE_TURBO_MODEL_FRAGMENT = 'whisper-large-v3-turbo'
const SMALL_MODEL_FRAGMENT = 'whisper-small'

export function getWhisperWebGpuBatchSize(modelId: string): number {
  if (modelId.includes(LARGE_TURBO_MODEL_FRAGMENT)) return 1
  if (modelId.includes(SMALL_MODEL_FRAGMENT)) return 4
  return 8
}
