import type { ClientRenderStatus } from '../hooks/use-client-render'

export const MIN_ETA_ELAPSED_SECONDS = 3
const EMA_ALPHA = 0.25

export interface EtaSmootherState {
  smoothedSeconds: number | null
  lastSampleKey: string | null
  lastResult: number | null
}

export function createEtaSmootherState(): EtaSmootherState {
  return { smoothedSeconds: null, lastSampleKey: null, lastResult: null }
}

export interface EtaSample {
  status: ClientRenderStatus
  elapsedSeconds: number
  renderedFrames: number | undefined
  totalFrames: number | undefined
  progress: number
}

/**
 * Computes a smoothed remaining-time estimate (in whole seconds) during active rendering/encoding.
 * Returns `null` during preparation, before a few seconds have elapsed, or during final mux/write
 * so the estimate never jumps wildly at the end. Deduplicates identical samples so React re-renders
 * never mutate EMA decay.
 */
export function updateSmoothedEta(state: EtaSmootherState, sample: EtaSample): number | null {
  const { status, elapsedSeconds, renderedFrames, totalFrames, progress } = sample
  const sampleKey = `${status}|${elapsedSeconds}|${renderedFrames ?? ''}|${totalFrames ?? ''}|${progress}`
  if (state.lastSampleKey === sampleKey) {
    return state.lastResult
  }
  state.lastSampleKey = sampleKey

  if (status === 'preparing' || status === 'idle' || elapsedSeconds <= 0) {
    state.smoothedSeconds = null
    state.lastResult = null
    return null
  }

  if (status !== 'rendering' && status !== 'encoding') {
    state.lastResult = null
    return null
  }

  if (elapsedSeconds < MIN_ETA_ELAPSED_SECONDS) {
    state.lastResult = null
    return null
  }

  let rawRemaining: number | null = null
  if (
    renderedFrames !== undefined &&
    totalFrames !== undefined &&
    renderedFrames > 0 &&
    totalFrames > renderedFrames
  ) {
    const framesPerSecond = renderedFrames / elapsedSeconds
    if (framesPerSecond > 0) {
      rawRemaining = (totalFrames - renderedFrames) / framesPerSecond
    }
  } else if (Number.isFinite(progress) && progress >= 2 && progress < 99) {
    rawRemaining = elapsedSeconds * ((100 - progress) / progress)
  }

  if (rawRemaining === null || !Number.isFinite(rawRemaining) || rawRemaining <= 0) {
    state.lastResult = null
    return null
  }

  if (state.smoothedSeconds === null) {
    state.smoothedSeconds = rawRemaining
  } else {
    state.smoothedSeconds =
      EMA_ALPHA * rawRemaining + (1 - EMA_ALPHA) * state.smoothedSeconds
  }

  state.lastResult = Math.max(1, Math.round(state.smoothedSeconds))
  return state.lastResult
}
