import { EffectsPipeline, type GpuEffectInstance } from '@/_legacy/infrastructure/gpu-effects'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('ColorGradeTileRenderer')

let pipeline: EffectsPipeline | null | undefined = undefined
let pipelinePromise: Promise<EffectsPipeline | null> | null = null

async function getPipeline(): Promise<EffectsPipeline | null> {
  if (pipeline !== undefined) return pipeline
  if (!pipelinePromise) pipelinePromise = EffectsPipeline.create()
  pipeline = await pipelinePromise
  pipelinePromise = null
  return pipeline
}

const IMAGE_CACHE_MAX = 64
const imageCache = new Map<string, Promise<HTMLImageElement | null>>()

function loadImage(url: string): Promise<HTMLImageElement | null> {
  const cached = imageCache.get(url)
  if (cached) {
    imageCache.delete(url)
    imageCache.set(url, cached)
    return cached
  }
  const promise = new Promise<HTMLImageElement | null>((resolve) => {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => resolve(img)
    img.onerror = () => resolve(null)
    img.src = url
  })
  imageCache.set(url, promise)
  while (imageCache.size > IMAGE_CACHE_MAX) {
    const oldest = imageCache.keys().next().value
    if (oldest === undefined) break
    imageCache.delete(oldest)
  }
  return promise
}

let queueTail: Promise<unknown> = Promise.resolve()

function enqueue<T>(task: () => Promise<T>): Promise<T> {
  const run = queueTail.then(task, task)
  queueTail = run.catch(() => undefined)
  return run
}

export async function renderGradedTileFrame(
  frameUrl: string,
  instances: GpuEffectInstance[],
  maxDimension: number,
): Promise<Blob | null> {
  if (instances.length === 0 || maxDimension < 2) return null

  const pipe = await getPipeline()
  if (!pipe) return null

  const img = await loadImage(frameUrl)
  if (!img || img.naturalWidth < 2 || img.naturalHeight < 2) return null

  const scale = Math.min(1, maxDimension / Math.max(img.naturalWidth, img.naturalHeight))
  const width = Math.max(2, Math.round(img.naturalWidth * scale))
  const height = Math.max(2, Math.round(img.naturalHeight * scale))

  return enqueue(async () => {
    try {
      const source = new OffscreenCanvas(width, height)
      const ctx = source.getContext('2d')
      if (!ctx) return null
      ctx.drawImage(img, 0, 0, width, height)

      const result = pipe.applyEffectsToCanvas(source, instances)
      if (!result) return null

      const bitmap = await createImageBitmap(result)
      const out = new OffscreenCanvas(width, height)
      const outCtx = out.getContext('2d')
      if (!outCtx) {
        bitmap.close()
        return null
      }
      outCtx.drawImage(bitmap, 0, 0)
      bitmap.close()

      return await out.convertToBlob({ type: 'image/jpeg', quality: 0.85 })
    } catch (error) {
      logger.warn('Failed to render graded tile frame', error)
      return null
    }
  })
}
