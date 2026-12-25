import type { ClientRenderStatus } from '../hooks/use-client-render'

export const MIN_ETA_ELAPSED_SECONDS = 3
const EMA_ALPHA = 0.25

export interface EtaSmootherState {
  smoothedSeconds: number | null
}

export function createEtaSmootherState(): EtaSmootherState {
  return { smoothedSeconds: null }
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
 * so the estimate never jumps wildly at the end.
 */
export function updateSmoothedEta(state: EtaSmootherState, sample: EtaSample): number | null {
  const { status, elapsedSeconds, renderedFrames, totalFrames, progress } = sample

  if (status === 'preparing' || status === 'idle' || elapsedSeconds <= 0) {
    state.smoothedSeconds = null
    return null
  }

  if (status !== 'rendering' && status !== 'encoding') {
    return null
  }

  if (elapsedSeconds < MIN_ETA_ELAPSED_SECONDS) {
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
    return null
  }

  if (state.smoothedSeconds === null) {
    state.smoothedSeconds = rawRemaining
  } else {
    state.smoothedSeconds =
      EMA_ALPHA * rawRemaining + (1 - EMA_ALPHA) * state.smoothedSeconds
  }

  return Math.max(1, Math.round(state.smoothedSeconds))
}
