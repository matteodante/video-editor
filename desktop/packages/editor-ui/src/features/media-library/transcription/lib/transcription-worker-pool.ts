import type { TranscriptionEngine } from '../types'

const IDLE_EVICT_MS = 120_000

const workerFactories: Record<TranscriptionEngine, () => Worker> = {
  whisper: () =>
    new Worker(new URL('../workers/whisper.worker.ts', import.meta.url), { type: 'module' }),
  parakeet: () =>
    new Worker(new URL('../workers/parakeet.worker.ts', import.meta.url), { type: 'module' }),
}

const workers: Partial<Record<TranscriptionEngine, Worker>> = {}
const idleTimers: Partial<Record<TranscriptionEngine, ReturnType<typeof setTimeout>>> = {}

function clearIdleTimer(engine: TranscriptionEngine): void {
  const timer = idleTimers[engine]
  if (timer !== undefined) {
    clearTimeout(timer)
    delete idleTimers[engine]
  }
}

export function acquireTranscriptionWorker(engine: TranscriptionEngine): Worker {
  clearIdleTimer(engine)
  let worker = workers[engine]
  if (!worker) {
    worker = workerFactories[engine]()
    workers[engine] = worker
  }
  return worker
}

export function releaseTranscriptionWorker(engine: TranscriptionEngine): void {
  if (!workers[engine]) return
  clearIdleTimer(engine)
  idleTimers[engine] = setTimeout(() => disposeTranscriptionWorker(engine), IDLE_EVICT_MS)
}

export function disposeTranscriptionWorker(engine: TranscriptionEngine): void {
  clearIdleTimer(engine)
  workers[engine]?.terminate()
  delete workers[engine]
}
