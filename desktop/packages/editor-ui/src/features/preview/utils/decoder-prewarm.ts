/**
 * Decoder Prewarm Stub (M8b)
 *
 * Frame decoding and the 256 MB decoded-frame cache live in the native Rust engine
 * (`Videos`), so browser WebCodecs prewarm workers are retired. Retains lightweight
 * signature-compatible exports for remaining `_legacy/` callers.
 */

export interface DecoderPrewarmMetricsSnapshot {
  requests: number
  cacheHits: number
  inflightReuses: number
  workerPosts: number
  workerSuccesses: number
  workerFailures: number
  queuedRequests: number
  supersededRequests: number
  waitRequests: number
  waitMatches: number
  waitResolved: number
  waitTimeouts: number
  cacheSources: number
  cacheBitmaps: number
  cacheSourceEvictions: number
  poolSize: number
  activeWorkerReady: boolean
  activeRequests: number
  activeCacheHits: number
  activeWorkerPosts: number
  activeCancellations: number
  activeSupersededRequests: number
  activeLookaheadPosts: number
  activeExtractorCount: number
  activeExtractorPeak: number
  activeReadyNotifications: number
  activeWorkerRestarts: number
  activeLastInitMs: number
  activeLastDecodeMs: number
  fallbackRequests: number
  fallbackCacheHits: number
  fallbackBitmaps: number
  fallbackSourceEvictions: number
  fallbackReadyNotifications: number
  exactFallbackReplacements: number
}

export interface ActivePreviewPreseekRequest {
  src: string
  timestamp: number
  lookaheadTimestamps?: number[]
}

const ZERO_METRICS: DecoderPrewarmMetricsSnapshot = {
  requests: 0,
  cacheHits: 0,
  inflightReuses: 0,
  workerPosts: 0,
  workerSuccesses: 0,
  workerFailures: 0,
  queuedRequests: 0,
  supersededRequests: 0,
  waitRequests: 0,
  waitMatches: 0,
  waitResolved: 0,
  waitTimeouts: 0,
  cacheSources: 0,
  cacheBitmaps: 0,
  cacheSourceEvictions: 0,
  poolSize: 0,
  activeWorkerReady: false,
  activeRequests: 0,
  activeCacheHits: 0,
  activeWorkerPosts: 0,
  activeCancellations: 0,
  activeSupersededRequests: 0,
  activeLookaheadPosts: 0,
  activeExtractorCount: 0,
  activeExtractorPeak: 0,
  activeReadyNotifications: 0,
  activeWorkerRestarts: 0,
  activeLastInitMs: 0,
  activeLastDecodeMs: 0,
  fallbackRequests: 0,
  fallbackCacheHits: 0,
  fallbackBitmaps: 0,
  fallbackSourceEvictions: 0,
  fallbackReadyNotifications: 0,
  exactFallbackReplacements: 0,
}

export function warmDecoderPrewarmWorkerPool(): void {}

export function cacheActivePreviewFallbackBitmap(
  _src: string,
  _timestamp: number,
  _proxyTimestamp: number,
  bitmap: ImageBitmap,
): void {
  bitmap.close()
}

export function getCachedActivePreviewFallbackBitmap(
  _src: string,
  _timestamp: number,
  _toleranceSeconds?: number,
): ImageBitmap | null {
  return null
}

export function activePreviewPreseek(
  _request: ActivePreviewPreseekRequest,
): Promise<ImageBitmap | null> {
  return Promise.resolve(null)
}

export function setActivePreviewRenderTarget(_frame: number | null): void {}

export function settleActivePreviewRenderTarget(_frame: number): void {}

export function replaceActivePreviewSourceTargets(_bySource: Map<string, number[]>): void {}

export function isActivePreviewFrameSuperseded(_frame: number): boolean {
  return false
}

export function isActivePreviewFrameCurrent(_frame: number): boolean {
  return false
}

export function isActivePreviewFrameDecodeReady(_frame: number): boolean {
  return true
}

export function isActivePreviewSourceTarget(
  _src: string,
  _timestamp: number,
  _toleranceSeconds?: number,
): boolean {
  return false
}

export function subscribeActivePreviewReady(
  _listener: (src: string, timestamp: number) => void,
): () => void {
  return () => {}
}

export function isActivePreviewTargetSuperseded(
  _src: string,
  _timestamp: number,
  _toleranceSeconds?: number,
): boolean {
  return false
}

export function backgroundPreseek(_src: string, _timestamp: number): Promise<ImageBitmap | null> {
  return Promise.resolve(null)
}

export function backgroundBatchPreseek(
  _src: string,
  _timestamps: number[],
  _options?: {
    signal?: AbortSignal
    cacheCapacity?: number
    toleranceSeconds?: number
    onBitmapReady?: (timestamp: number, bitmap: ImageBitmap) => void
  },
): Promise<Map<number, ImageBitmap>> {
  return Promise.resolve(new Map())
}

export function getCachedPredecodedBitmap(
  _src: string,
  _timestamp: number,
  _toleranceSeconds?: number,
): ImageBitmap | null {
  return null
}

export async function waitForInflightPredecodedBitmap(
  _src: string,
  _timestamp: number,
  _toleranceSeconds?: number,
  _maxWaitMs?: number,
): Promise<ImageBitmap | null> {
  return null
}

export function disposePrewarmWorker(): void {}

export function getDecoderPrewarmMetricsSnapshot(): DecoderPrewarmMetricsSnapshot {
  return { ...ZERO_METRICS }
}
