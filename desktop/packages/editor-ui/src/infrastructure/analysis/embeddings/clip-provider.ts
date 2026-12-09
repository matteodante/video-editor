import { createLogger } from '@/shared/logging/logger'
import { createClipWorker } from './create-clip-worker'
import type { EmbeddingsOptions } from './types'
import { addAbortableWorkerMessageListener } from './worker-message-listener'

const log = createLogger('ClipProvider')

export const CLIP_MODEL_ID = 'Xenova/clip-vit-base-patch32'
export const CLIP_EMBEDDING_DIM = 512

const INIT_TIMEOUT_MS = 120_000

let worker: Worker | null = null
let readyPromise: Promise<void> | null = null
let nextId = 0

function getWorker(): Worker {
  if (!worker) {
    worker = createClipWorker()
    worker.addEventListener('error', (event) => {
      log.error('CLIP worker errored', event.message)
    })
  }
  return worker
}

function ensureReady(options: EmbeddingsOptions = {}): Promise<void> {
  if (readyPromise) return readyPromise
  const w = getWorker()

  readyPromise = new Promise<void>((resolve, reject) => {
    let removeWorkerMessageListener = () => {}
    const timeout = setTimeout(() => {
      cleanup()
      reject(new Error('CLIP worker init timed out'))
    }, INIT_TIMEOUT_MS)

    const cleanup = () => {
      clearTimeout(timeout)
      removeWorkerMessageListener()
    }

    const onAbort = () => {
      cleanup()
      reject(options.signal?.reason ?? new Error('CLIP init aborted'))
    }

    const onMessage = (event: MessageEvent) => {
      const message = event.data
      if (message.type === 'ready') {
        cleanup()
        resolve()
        return
      }
      if (message.type === 'progress') {
        options.onProgress?.({ stage: 'loading-model', percent: message.percent ?? 0 })
        return
      }
      if (message.type === 'error' && message.id === undefined) {
        cleanup()
        reject(new Error(message.message ?? 'CLIP worker init failed'))
      }
    }

    const detachListener = addAbortableWorkerMessageListener({
      worker: w,
      signal: options.signal,
      onAbort,
      onMessage,
    })
    if (!detachListener) return
    removeWorkerMessageListener = detachListener

    w.postMessage({ type: 'init' })
  })

  readyPromise.catch(() => {
    readyPromise = null
  })

  return readyPromise
}

type EmbedRequest = { kind: 'images'; payload: Blob[] } | { kind: 'text'; payload: string[] }

function runEmbed(request: EmbedRequest, options: EmbeddingsOptions = {}): Promise<Float32Array[]> {
  if (request.payload.length === 0) return Promise.resolve([])

  return ensureReady(options).then(
    () =>
      new Promise<Float32Array[]>((resolve, reject) => {
        const id = ++nextId
        const w = getWorker()
        let removeWorkerMessageListener = () => {}

        const cleanup = () => {
          removeWorkerMessageListener()
        }

        const onAbort = () => {
          cleanup()
          reject(options.signal?.reason ?? new Error('CLIP embed aborted'))
        }

        const onMessage = (event: MessageEvent) => {
          const message = event.data
          if (message.id !== id) return
          if (message.type === 'vectors') {
            cleanup()
            resolve(message.vectors as Float32Array[])
            return
          }
          if (message.type === 'error') {
            cleanup()
            reject(new Error(message.message ?? 'CLIP embed failed'))
          }
        }

        const detachListener = addAbortableWorkerMessageListener({
          worker: w,
          signal: options.signal,
          onAbort,
          onMessage,
        })
        if (!detachListener) return
        removeWorkerMessageListener = detachListener

        if (request.kind === 'images') {
          w.postMessage({ type: 'embed-images', id, blobs: request.payload })
        } else {
          w.postMessage({ type: 'embed-text', id, texts: request.payload })
        }
      }),
  )
}

const CLIP_QUERY_TEMPLATES = [
  (q: string) => `a photo of ${q}`,
  (q: string) => `a picture of ${q}`,
  (q: string) => `a scene showing ${q}`,
  (q: string) => q,
]

function averageAndNormalize(vectors: Float32Array[]): Float32Array {
  const dim = vectors[0]!.length
  const out = new Float32Array(dim)
  for (const v of vectors) {
    for (let i = 0; i < dim; i += 1) out[i] = (out[i] ?? 0) + (v[i] ?? 0)
  }
  let sum = 0
  for (let i = 0; i < dim; i += 1) sum += out[i]! * out[i]!
  const norm = Math.sqrt(sum) || 1
  for (let i = 0; i < dim; i += 1) out[i] = (out[i] ?? 0) / norm
  return out
}

export const clipProvider = {
  ensureReady,

  embedImages(blobs: Blob[], options?: EmbeddingsOptions): Promise<Float32Array[]> {
    return runEmbed({ kind: 'images', payload: blobs }, options)
  },

  embedTextForImages(texts: string[], options?: EmbeddingsOptions): Promise<Float32Array[]> {
    return runEmbed({ kind: 'text', payload: texts }, options)
  },

  async embedQueryForImages(
    query: string,
    options?: EmbeddingsOptions,
  ): Promise<Float32Array | null> {
    const trimmed = query.trim()
    if (!trimmed) return null
    const templates = CLIP_QUERY_TEMPLATES.map((t) => t(trimmed))
    const vectors = await runEmbed({ kind: 'text', payload: templates }, options)
    if (vectors.length === 0) return null
    return averageAndNormalize(vectors)
  },

  dispose(): void {
    if (!worker) return
    worker.postMessage({ type: 'dispose' })
    worker.terminate()
    worker = null
    readyPromise = null
  },
}
