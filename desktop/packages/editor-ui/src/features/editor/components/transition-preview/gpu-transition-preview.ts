import type { TransitionPipeline } from '@/_legacy/infrastructure/gpu-transitions'
import { createLogger } from '@/shared/logging/logger'

const log = createLogger('GpuTransitionPreview')

let initPromise: Promise<TransitionPipeline | null> | null = null
let pipeline: TransitionPipeline | null = null

export function ensureGpuTransitionPipeline(): Promise<TransitionPipeline | null> {
  if (initPromise) return initPromise
  initPromise = (async () => {
    try {
      const { EffectsPipeline } = await import('@/_legacy/infrastructure/gpu-effects')
      const device = await EffectsPipeline.requestCachedDevice()
      if (!device) return null
      const { TransitionPipeline } = await import('@/_legacy/infrastructure/gpu-transitions')
      pipeline = TransitionPipeline.create(device)
      return pipeline
    } catch (error) {
      log.warn('Failed to initialize GPU transition preview pipeline', { error: String(error) })
      return null
    }
  })()
  return initPromise
}

export function getReadyGpuTransitionPipeline(): TransitionPipeline | null {
  return pipeline
}
