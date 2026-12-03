import EmbeddingsWorker from './embeddings-worker.ts?worker'

export function createEmbeddingsWorker(): Worker {
  return new EmbeddingsWorker()
}
