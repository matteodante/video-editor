export const EMBEDDING_MODEL_ID = 'Xenova/all-MiniLM-L6-v2'
export const EMBEDDING_MODEL_DIM = 384

export interface EmbeddingsProgress {
  stage: 'loading-model' | 'idle'
  percent: number
}

export interface EmbeddingsOptions {
  onProgress?: (progress: EmbeddingsProgress) => void
  signal?: AbortSignal
}

export interface EmbeddingsProvider {
  ensureReady(options?: EmbeddingsOptions): Promise<void>
  embed(text: string, options?: EmbeddingsOptions): Promise<Float32Array>
  embedBatch(texts: string[], options?: EmbeddingsOptions): Promise<Float32Array[]>
  dispose(): void
}
