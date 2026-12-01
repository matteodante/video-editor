/**
 * Filmstrip Cache Service
 *
 * Simple service that:
 * 1. Manages extraction worker
 * 2. Provides object URLs from persisted filmstrip storage
 * 3. Notifies subscribers when new frames are available
 *
 * No ImageBitmaps in memory - just URLs for <img> tags.
 */

import { createLogger } from '@/shared/logging/logger'
import { getSideWork } from '@/_legacy/side-work'
import {
  registerObjectUrl,
  unregisterObjectUrl,
} from '@/_legacy/infrastructure/browser/object-url-registry'

const logger = createLogger('FilmstripCache')

import {
  FILMSTRIP_EXTRACT_WIDTH,
  FILMSTRIP_EXTRACT_HEIGHT,
  THUMBNAIL_WIDTH,
} from '@/features/timeline/constants'
import { filmstripStorage, type FilmstripFrame } from './filmstrip-storage'
import { fitFilmstripFrameSize } from '../utils/fit-filmstrip-frame-size'
import { FilmstripMemoryState } from './filmstrip-memory-state'
import {
  BACKGROUND_STRIDE_LONG,
  BACKGROUND_STRIDE_MEDIUM,
  BACKGROUND_STRIDE_VERY_LONG,
  CACHE_EVICT_IDLE_MS,
  FRAME_RATE,
  IMAGE_FORMAT,
  IMAGE_QUALITY,
  LONG_CLIP_FRAME_THRESHOLD,
  MAX_FILMSTRIP_TARGET_FRAMES,
  MAX_PRIORITY_DENSE_FRAMES,
  MEDIUM_CLIP_FRAME_THRESHOLD,
  MEMORY_CHECK_INTERVAL_MS,
  MEMORY_SOFT_LIMIT_BYTES,
  MEMORY_TARGET_BYTES,
  MIN_FILMSTRIP_TARGET_FRAMES,
  TARGET_FRAME_BUDGET_SCALE,
  VERY_LONG_CLIP_FRAME_THRESHOLD,
} from './filmstrip-cache-config'
import {
  FilmstripMetricsAccumulator,
  type ExtractionMetrics,
  type ExtractionOutcome,
  type FilmstripMetricsSnapshot,
} from './filmstrip-cache-metrics'

export { THUMBNAIL_WIDTH }
export type { FilmstripFrame }

export interface Filmstrip {
  frames: FilmstripFrame[]
  isComplete: boolean
  isExtracting: boolean
  progress: number
}

type FilmstripUpdateCallback = (filmstrip: Filmstrip) => void

interface WorkerState {
  completed: boolean
}

interface PendingExtraction {
  mediaId: string
  blobUrl: string
  duration: number
  skipIndices: number[]
  priorityRange: PriorityFrameRange | null
  forceSingleWorker: boolean
  fallbackAttempted: boolean
  isVideoFallback: boolean
  workers: WorkerState[]
  totalFrames: number
  progressFrames: number
  targetIndices: number[]
  phaseTargetIndices: number[]
  targetFrameCount: number | null
  requestedFrameIndices: number[] | null
  unavailableTargetIndices: Set<number>
  priorityOnly: boolean
  persistCompleteToStorage: boolean
  completedWorkers: number
  onProgress?: (progress: number) => void
  // Track frames incrementally during extraction
  extractedFrames: Map<number, FilmstripFrame>
  lastNotifyAt: number
  lastNotifiedFrameCount: number
  metrics: ExtractionMetrics
}

interface PriorityFrameRange {
  startIndex: number
  endIndex: number
}

interface PriorityTimeWindow {
  startTime: number
  endTime: number
}

interface FilmstripLoadOptions {
  targetFrameCount?: number
  targetFrameIndices?: number[]
}

interface StartExtractionOptions extends FilmstripLoadOptions {
  priorityOnly?: boolean
}

class FilmstripCacheService {
  private cache = new Map<string, Filmstrip>()
  private readonly memoryState = new FilmstripMemoryState()
  private pendingExtractions = new Map<string, PendingExtraction>()
  private updateCallbacks = new Map<string, Set<FilmstripUpdateCallback>>()
  private loadingPromises = new Map<string, Promise<Filmstrip>>()
  private activeExtractions = new Set<string>()
  private sideWorkSubscription: (() => void) | null = null
  private extractionQueue: string[] = []
  private mediaPathResolver: ((mediaId: string) => string | undefined) | null = null
  private readonly metrics = new FilmstripMetricsAccumulator()
  private lastMemoryCheckAt = 0

  setMediaPathResolver(resolver: (mediaId: string) => string | undefined): void {
    this.mediaPathResolver = resolver
  }
  // Generation counters guard against clearMedia/clearAll racing with an
  // in-flight loadFromDisk: an async hydration captures the token at the
  // start and discards its writes when the token has moved on.
  private mediaGeneration = new Map<string, number>()
  private globalGeneration = 0
  private activeConsumerCounts = new Map<string, number>()
  private unavailableIndicesByMedia = new Map<string, Set<number>>()

  private currentGenerationToken(mediaId: string): string {
    return `${this.globalGeneration}:${this.mediaGeneration.get(mediaId) ?? 0}`
  }

  private bumpMediaGeneration(mediaId: string): void {
    const next = (this.mediaGeneration.get(mediaId) ?? 0) + 1
    this.mediaGeneration.set(mediaId, next)
  }

  acquireConsumer(mediaId: string): () => void {
    const nextCount = (this.activeConsumerCounts.get(mediaId) ?? 0) + 1
    this.activeConsumerCounts.set(mediaId, nextCount)
    let released = false
    return () => {
      if (released) return
      released = true
      const current = this.activeConsumerCounts.get(mediaId) ?? 0
      if (current <= 1) {
        this.activeConsumerCounts.delete(mediaId)
        this.abort(mediaId)
      } else {
        this.activeConsumerCounts.set(mediaId, current - 1)
      }
    }
  }

  prewarm(): void {
    // M8b: Rust filmstrip extraction needs no JS WebCodecs worker prewarm.
  }

  private get cacheBytes(): number {
    return this.memoryState.sizeBytes
  }

  private getQueueScore(mediaId: string): number {
    const pending = this.pendingExtractions.get(mediaId)
    if (!pending) return Number.POSITIVE_INFINITY
    return pending.metrics.framesToExtract
  }

  /**
   * `performance.memory` is Chrome-only.
   * On browsers without it (e.g. Firefox/Safari), `isSoftMemoryPressure`/`isHardMemoryPressure`
   * use cache-bytes-only heuristics, so external tab/browser memory pressure is not observable.
   */
  private getUsedJsHeapBytes(): number | null {
    if (typeof performance === 'undefined') return null
    const withMemory = performance as Performance & {
      memory?: { usedJSHeapSize?: number }
    }
    const used = withMemory.memory?.usedJSHeapSize
    if (typeof used !== 'number' || !Number.isFinite(used) || used <= 0) {
      return null
    }
    return used
  }

  private isSoftMemoryPressure(): boolean {
    // `usedJSHeapSize` is process-wide JS heap, not filmstrip-only memory. Unrelated
    // allocations can trigger this branch, which intentionally throttles extraction
    // concurrency in `getMaxConcurrentExtractions()` even when `cacheBytes` is low.
    const usedHeap = this.getUsedJsHeapBytes()
    if (usedHeap !== null && usedHeap >= MEMORY_SOFT_LIMIT_BYTES) {
      return true
    }
    return this.cacheBytes >= MEMORY_SOFT_LIMIT_BYTES
  }

  private isHardMemoryPressure(): boolean {
    // Same caveat as soft pressure: a large non-filmstrip heap spike can trip this
    // check and defer work in `startPendingExtraction()` until pressure clears.
    const usedHeap = this.getUsedJsHeapBytes()
    if (usedHeap !== null && usedHeap >= MEMORY_TARGET_BYTES) {
      return true
    }
    return this.cacheBytes >= MEMORY_TARGET_BYTES
  }

  private updateCacheMeta(mediaId: string, filmstrip: Filmstrip): void {
    this.memoryState.updateEntry(mediaId, filmstrip)
  }

  private touchCacheEntry(mediaId: string): void {
    this.memoryState.touchEntry(mediaId, this.cache.get(mediaId) ?? null)
  }

  private clearCacheMeta(mediaId: string): void {
    this.memoryState.clearEntry(mediaId)
  }

  private closeBitmap(bitmap: ImageBitmap): void {
    try {
      bitmap.close()
    } catch {
      // Already closed or detached.
    }
  }

  private closeBitmapFrames(frames: Iterable<FilmstripFrame>): void {
    for (const frame of frames) {
      if (frame.bitmap) {
        this.closeBitmap(frame.bitmap)
      }
    }
  }

  private closeReplacedBitmapFrames(
    previous: Filmstrip | null | undefined,
    next: Filmstrip | null | undefined,
  ): void {
    if (!previous?.frames?.length) return

    const retainedBitmaps = new Set<ImageBitmap>()
    for (const frame of next?.frames ?? []) {
      if (frame.bitmap) {
        retainedBitmaps.add(frame.bitmap)
      }
    }

    for (const frame of previous.frames) {
      if (frame.bitmap && !retainedBitmaps.has(frame.bitmap)) {
        this.closeBitmap(frame.bitmap)
      }
    }
  }

  private clearIdleEvictionTimer(mediaId: string): void {
    this.memoryState.clearIdleTimer(mediaId)
  }

  private scheduleIdleEviction(mediaId: string): void {
    this.clearIdleEvictionTimer(mediaId)
    if (this.pendingExtractions.has(mediaId)) return
    if (this.hasSubscribers(mediaId)) return
    if (!this.cache.has(mediaId)) return

    this.memoryState.scheduleIdleTimer(mediaId, CACHE_EVICT_IDLE_MS, () => {
      // Idle eviction: close decoded bitmaps to free GPU/heap memory but keep
      // the cache entry + object URLs alive. Re-display will hit the cache
      // (no OPFS read) and render as <img src> instead of bitmap-canvas.
      this.softEvictMedia(mediaId, 'idle-timeout')
    })
  }

  private hasSubscribers(mediaId: string): boolean {
    const callbacks = this.updateCallbacks.get(mediaId)
    return !!callbacks && callbacks.size > 0
  }

  hasPendingExtraction(mediaId: string): boolean {
    return this.pendingExtractions.has(mediaId) || this.loadingPromises.has(mediaId)
  }

  /**
   * Soft eviction: close decoded bitmaps but keep frames + object URLs in the
   * in-memory cache. Memory cost drops from ~14MB/clip (bitmaps) to ~300KB/clip
   * (JPEG blobs referenced by object URLs). Re-display reuses the cached URLs
   * with no OPFS round-trip.
   */
  private softEvictMedia(mediaId: string, reason: string): boolean {
    if (this.pendingExtractions.has(mediaId)) return false
    const cached = this.cache.get(mediaId)
    if (!cached) return false
    if (!cached.frames.some((frame) => frame.bitmap)) {
      // Nothing to free — entry is already bitmap-less.
      this.clearIdleEvictionTimer(mediaId)
      return false
    }

    // Build a new frames array with bitmaps removed. Frames that have a
    // bitmap but no URL are unrenderable without the bitmap, so leave those
    // untouched (extraction is still in flight or never persisted JPEGs).
    const bitmapsToClose: ImageBitmap[] = []
    const downgradedFrames = cached.frames.map((frame) => {
      if (!frame.bitmap) return frame
      if (!frame.url) return frame
      bitmapsToClose.push(frame.bitmap)
      const { bitmap: _bitmap, ...rest } = frame
      void _bitmap
      return rest
    })

    const downgraded: Filmstrip = { ...cached, frames: downgradedFrames }
    this.cache.set(mediaId, downgraded)
    this.updateCacheMeta(mediaId, downgraded)
    for (const bitmap of bitmapsToClose) {
      this.closeBitmap(bitmap)
    }
    this.clearIdleEvictionTimer(mediaId)

    // Notify mounted subscribers so any visible <canvas> tiles re-render as
    // <img>. In practice idle eviction only fires after subscribers have
    // dropped, but this is safe either way.
    const callbacks = this.updateCallbacks.get(mediaId)
    if (callbacks) {
      for (const callback of callbacks) {
        callback(downgraded)
      }
    }

    logger.debug(`Soft-evicted in-memory filmstrip bitmaps ${mediaId} (${reason})`)
    return true
  }

  private tryEvictMedia(mediaId: string, reason: string): boolean {
    if (this.pendingExtractions.has(mediaId)) return false
    if (this.hasSubscribers(mediaId)) return false
    const cached = this.cache.get(mediaId)
    if (!cached) return false

    this.cache.delete(mediaId)
    this.closeBitmapFrames(cached.frames)
    this.clearCacheMeta(mediaId)
    filmstripStorage.revokeUrls(mediaId)
    this.clearIdleEvictionTimer(mediaId)
    logger.debug(`Evicted in-memory filmstrip ${mediaId} (${reason})`)
    return true
  }

  private enforceMemoryBudget(force = false): void {
    const now = Date.now()
    if (!force && now - this.lastMemoryCheckAt < MEMORY_CHECK_INTERVAL_MS) {
      return
    }
    this.lastMemoryCheckAt = now

    const usedHeap = this.getUsedJsHeapBytes()
    const shouldTrim =
      force ||
      this.cacheBytes > MEMORY_SOFT_LIMIT_BYTES ||
      (usedHeap !== null && usedHeap > MEMORY_SOFT_LIMIT_BYTES)
    if (!shouldTrim) return

    const evictable = this.memoryState.getEvictionCandidates({
      hasSubscribers: (mediaId) => this.hasSubscribers(mediaId),
      pendingMediaIds: this.pendingExtractions,
    })

    for (const mediaId of evictable) {
      if (this.cacheBytes <= MEMORY_SOFT_LIMIT_BYTES) {
        break
      }

      this.tryEvictMedia(mediaId, 'memory-pressure')
    }
  }

  private getMaxConcurrentExtractions(): number {
    const sideWork = getSideWork()
    if (!this.sideWorkSubscription) {
      // A wider lane (or the end of a hold) lets queued extractions start.
      this.sideWorkSubscription = sideWork.subscribe(() => this.startNextQueuedExtraction())
    }
    // The pilot is playing or exporting: one extraction at a time.
    const base = sideWork.isHeld() ? 1 : sideWork.width('decode')

    if (this.isHardMemoryPressure()) {
      return 1
    }
    if (this.isSoftMemoryPressure()) {
      return Math.min(base, 2)
    }
    return base
  }

  private buildPriorityIndices(
    totalFrames: number,
    priorityRange: PriorityFrameRange | null,
  ): number[] {
    if (!priorityRange || totalFrames <= 0) return []

    const rangeStart = Math.max(0, Math.min(totalFrames - 1, priorityRange.startIndex))
    const rangeEnd = Math.max(rangeStart + 1, Math.min(totalFrames, priorityRange.endIndex))
    const rangeLength = Math.max(0, rangeEnd - rangeStart)
    if (rangeLength === 0) return []

    if (rangeLength <= MAX_PRIORITY_DENSE_FRAMES) {
      const dense: number[] = []
      for (let i = rangeStart; i < rangeEnd; i++) dense.push(i)
      return dense
    }

    const sampled = new Set<number>()
    const stride = Math.ceil(rangeLength / MAX_PRIORITY_DENSE_FRAMES)
    for (let i = rangeStart; i < rangeEnd; i += stride) sampled.add(i)
    sampled.add(rangeStart)
    sampled.add(rangeEnd - 1)
    return Array.from(sampled).sort((a, b) => a - b)
  }

  private normalizeTargetFrameCount(targetFrameCount?: number | null): number | null {
    if (
      typeof targetFrameCount !== 'number' ||
      !Number.isFinite(targetFrameCount) ||
      targetFrameCount <= 0
    ) {
      return null
    }

    return Math.max(1, Math.ceil(targetFrameCount))
  }

  private normalizeTargetFrameIndices(
    totalFrames: number,
    targetFrameIndices?: number[] | null,
  ): number[] {
    if (!Array.isArray(targetFrameIndices) || targetFrameIndices.length === 0 || totalFrames <= 0) {
      return []
    }

    const indices = new Set<number>()
    for (const index of targetFrameIndices) {
      if (typeof index !== 'number' || !Number.isFinite(index)) {
        continue
      }
      indices.add(Math.max(0, Math.min(totalFrames - 1, Math.round(index))))
    }

    return Array.from(indices).sort((a, b) => a - b)
  }

  private buildPriorityTargetIndices(
    totalFrames: number,
    priorityRange: PriorityFrameRange | null,
    targetFrameIndices?: number[] | null,
  ): number[] {
    const requestedFrameIndices = this.normalizeTargetFrameIndices(totalFrames, targetFrameIndices)
    if (requestedFrameIndices.length > 0) {
      return requestedFrameIndices
    }

    return this.buildPriorityIndices(totalFrames, priorityRange)
  }

  private getTargetFrameBudget(totalFrames: number, targetFrameCount?: number | null): number {
    if (totalFrames <= 0) return 0

    const normalizedTargetFrameCount = this.normalizeTargetFrameCount(targetFrameCount)
    const defaultBudget =
      totalFrames <= MIN_FILMSTRIP_TARGET_FRAMES
        ? totalFrames
        : Math.max(
            MIN_FILMSTRIP_TARGET_FRAMES,
            Math.min(
              totalFrames,
              Math.min(
                MAX_FILMSTRIP_TARGET_FRAMES,
                Math.round(Math.sqrt(totalFrames) * TARGET_FRAME_BUDGET_SCALE),
              ),
            ),
          )

    if (normalizedTargetFrameCount === null) {
      return defaultBudget
    }

    return Math.max(1, Math.min(totalFrames, Math.min(defaultBudget, normalizedTargetFrameCount)))
  }

  private getBackgroundStride(totalFrames: number): number {
    if (totalFrames <= MEDIUM_CLIP_FRAME_THRESHOLD) return 1
    if (totalFrames <= LONG_CLIP_FRAME_THRESHOLD) return BACKGROUND_STRIDE_MEDIUM
    if (totalFrames <= VERY_LONG_CLIP_FRAME_THRESHOLD) return BACKGROUND_STRIDE_LONG
    return BACKGROUND_STRIDE_VERY_LONG
  }

  private createExtractionMetrics(
    mediaId: string,
    totalFrames: number,
    targetIndices: number[],
    existingTargetCount: number,
    priorityRange: PriorityFrameRange | null,
  ): ExtractionMetrics {
    const startedAtMs = Date.now()
    return {
      id: crypto.randomUUID(),
      mediaId,
      startedAtMs,
      firstFrameAtMs: existingTargetCount > 0 ? startedAtMs : null,
      targetFrames: targetIndices.length,
      existingTargetFrames: existingTargetCount,
      framesToExtract: Math.max(0, targetIndices.length - existingTargetCount),
      priorityFrames: this.buildPriorityIndices(totalFrames, priorityRange).length,
      backgroundStride: this.getBackgroundStride(totalFrames),
      workerCount: 0,
      usedVideoFallback: false,
    }
  }

  private noteFirstFrame(metrics: ExtractionMetrics): void {
    this.metrics.noteFirstFrame(metrics)
  }

  private finalizeExtractionMetrics(
    metrics: ExtractionMetrics,
    outcome: ExtractionOutcome,
    extractedFrames: number,
  ): void {
    this.metrics.finalize(metrics, outcome, extractedFrames)
  }

  getMetricsSnapshot(): FilmstripMetricsSnapshot {
    return this.metrics.snapshot({
      cacheBytes: this.cacheBytes,
      cacheEntries: this.cache.size,
      activeExtractions: this.activeExtractions.size,
      queuedExtractions: this.extractionQueue.length,
      usedJSHeapBytes: this.getUsedJsHeapBytes(),
      maxConcurrentExtractions: this.getMaxConcurrentExtractions(),
    })
  }

  clearMetrics(): void {
    this.metrics.clear()
  }

  private buildTargetIndices(
    totalFrames: number,
    priorityRange: PriorityFrameRange | null,
    targetFrameCount?: number | null,
    targetFrameIndices?: number[] | null,
  ): number[] {
    if (totalFrames <= 0) return []

    const requestedFrameIndices = this.normalizeTargetFrameIndices(totalFrames, targetFrameIndices)
    if (requestedFrameIndices.length > 0) {
      return requestedFrameIndices
    }

    const target = new Set<number>()
    target.add(0)
    target.add(totalFrames - 1)

    const priorityIndices = this.buildPriorityIndices(totalFrames, priorityRange)
    for (const index of priorityIndices) target.add(index)

    if (totalFrames <= MIN_FILMSTRIP_TARGET_FRAMES) {
      for (let i = 0; i < totalFrames; i++) {
        target.add(i)
      }
      return Array.from(target).sort((a, b) => a - b)
    }

    const budget = this.getTargetFrameBudget(totalFrames, targetFrameCount)
    if (budget >= totalFrames) {
      for (let i = 0; i < totalFrames; i++) {
        target.add(i)
      }
      return Array.from(target).sort((a, b) => a - b)
    }

    // Adaptive background sampling:
    // - Keep priority range dense.
    // - Sample the non-priority tail with a duration-based stride.
    // - Treat budget as an upper bound, not a fill target.
    const stride = this.getBackgroundStride(totalFrames)
    const backgroundCandidates: number[] = []
    for (let i = 0; i < totalFrames; i += stride) {
      if (!target.has(i)) {
        backgroundCandidates.push(i)
      }
    }

    const remainingBudget = Math.max(0, budget - target.size)
    if (remainingBudget === 0 || backgroundCandidates.length === 0) {
      return Array.from(target).sort((a, b) => a - b)
    }

    if (backgroundCandidates.length <= remainingBudget) {
      for (const index of backgroundCandidates) target.add(index)
    } else {
      const step = backgroundCandidates.length / remainingBudget
      for (let i = 0; i < remainingBudget; i++) {
        const outsideIndex = Math.floor(i * step)
        const chosen = backgroundCandidates[Math.min(backgroundCandidates.length - 1, outsideIndex)]
        if (chosen !== undefined) target.add(chosen)
      }
    }

    return Array.from(target).sort((a, b) => a - b)
  }

  private needsRefinementForTarget(
    mediaId: string,
    frames: FilmstripFrame[],
    totalFrames: number,
    priorityRange: PriorityFrameRange | null,
    targetFrameCount?: number | null,
    targetFrameIndices?: number[] | null,
  ): boolean {
    if (frames.length === 0) return false
    const required = this.buildTargetIndices(
      totalFrames,
      priorityRange,
      targetFrameCount,
      targetFrameIndices,
    )
    if (required.length === 0) return false

    const available = new Set(frames.map((frame) => frame.index))
    const unavailable = this.unavailableIndicesByMedia.get(mediaId)
    return required.some((index) => !available.has(index) && !unavailable?.has(index))
  }

  private needsRefinementForRange(
    mediaId: string,
    frames: FilmstripFrame[],
    totalFrames: number,
    priorityRange: PriorityFrameRange | null,
  ): boolean {
    if (!priorityRange || frames.length === 0) return false
    const required = this.buildPriorityIndices(totalFrames, priorityRange)
    if (required.length === 0) return false

    const available = new Set(frames.map((frame) => frame.index))
    const unavailable = this.unavailableIndicesByMedia.get(mediaId)
    return required.some((index) => !available.has(index) && !unavailable?.has(index))
  }

  private getCompletionTargetIndices(pending: PendingExtraction): number[] {
    if (!pending.priorityOnly) {
      return pending.targetIndices
    }

    return this.buildTargetIndices(
      pending.totalFrames,
      pending.priorityRange,
      pending.targetFrameCount,
      pending.requestedFrameIndices,
    )
  }

  private shouldPersistCompletionMetadata(pending: PendingExtraction): boolean {
    return pending.persistCompleteToStorage
  }

  private isExactTargetMatch(actual: number[], expected: number[]): boolean {
    if (actual.length !== expected.length) {
      return false
    }

    for (let index = 0; index < actual.length; index += 1) {
      if (actual[index] !== expected[index]) {
        return false
      }
    }

    return true
  }

  private mergePriorityRanges(
    current: PriorityFrameRange | null,
    next: PriorityFrameRange | null,
  ): PriorityFrameRange | null {
    if (!current) return next
    if (!next) return current
    return {
      startIndex: Math.min(current.startIndex, next.startIndex),
      endIndex: Math.max(current.endIndex, next.endIndex),
    }
  }

  private continueExpandedTargetExtraction(
    pending: PendingExtraction,
    frames: FilmstripFrame[],
  ): boolean {
    if (this.isExactTargetMatch(pending.phaseTargetIndices, pending.targetIndices)) {
      return false
    }

    const satisfiedIndices = new Set<number>([
      ...pending.skipIndices,
      ...pending.unavailableTargetIndices,
      ...frames.map((frame) => frame.index),
    ])
    const hasMissingExpandedTarget = pending.targetIndices.some(
      (index) => !satisfiedIndices.has(index),
    )
    if (!hasMissingExpandedTarget) {
      pending.phaseTargetIndices = [...pending.targetIndices]
      return false
    }

    // The current phase is complete, so its workers can go back to the pool.
    // Keep the logical extraction pending and start one follow-up phase for the
    // append-only target union. This avoids aborting/restarting useful work when
    // multiple visible splits of the same media request different source frames.
    if (pending.workers.some((workerState) => !workerState.completed)) {
      return false
    }

    pending.workers = []
    pending.completedWorkers = 0
    pending.skipIndices = Array.from(satisfiedIndices).sort((a, b) => a - b)
    pending.phaseTargetIndices = [...pending.targetIndices]

    const satisfiedTargetCount = pending.targetIndices.reduce(
      (count, index) => (satisfiedIndices.has(index) ? count + 1 : count),
      0,
    )
    const progress = Math.min(
      99,
      Math.round((satisfiedTargetCount / Math.max(1, pending.targetIndices.length)) * 100),
    )
    this.notifyUpdate(pending.mediaId, {
      frames,
      isComplete: false,
      isExtracting: true,
      progress,
    })
    pending.onProgress?.(progress)
    this.startPendingExtraction(pending.mediaId)
    return true
  }

  private buildSettledFilmstrip(pending: PendingExtraction, frames: FilmstripFrame[]): Filmstrip {
    const completionTargetIndices = this.getCompletionTargetIndices(pending)
    const completionTargetSet = new Set(completionTargetIndices)
    const unavailableTargetIndices = pending.unavailableTargetIndices ?? new Set<number>()
    const extractedTargetCount = frames.reduce(
      (count, frame) => (completionTargetSet.has(frame.index) ? count + 1 : count),
      0,
    )
    let unavailableTargetCount = 0
    for (const index of unavailableTargetIndices) {
      if (completionTargetSet.has(index)) {
        unavailableTargetCount += 1
      }
    }
    const satisfiedTargetCount = Math.min(
      completionTargetIndices.length,
      extractedTargetCount + unavailableTargetCount,
    )
    const isComplete =
      completionTargetIndices.length === 0 ||
      satisfiedTargetCount === completionTargetIndices.length
    const progress =
      completionTargetIndices.length > 0
        ? Math.round((satisfiedTargetCount / completionTargetIndices.length) * 100)
        : 0

    return {
      frames,
      isComplete,
      isExtracting: false,
      progress: isComplete ? 100 : Math.min(99, progress),
    }
  }

  private waitForSettledFilmstrip(mediaId: string): Promise<Filmstrip> {
    const current = this.cache.get(mediaId)
    if (current && !current.isExtracting) {
      this.touchCacheEntry(mediaId)
      return Promise.resolve(current)
    }

    return new Promise((resolve) => {
      let unsubscribe: (() => void) | null = null
      let shouldUnsubscribe = false
      unsubscribe = this.subscribe(mediaId, (filmstrip) => {
        if (filmstrip.isExtracting) {
          return
        }
        if (unsubscribe) {
          unsubscribe()
        } else {
          shouldUnsubscribe = true
        }
        resolve(filmstrip)
      })
      if (shouldUnsubscribe) {
        unsubscribe()
      }
    })
  }

  needsPriorityRefinement(
    mediaId: string,
    duration: number,
    priorityRange?: PriorityFrameRange | null,
    targetFrameCount?: number,
    targetFrameIndices?: number[],
  ): boolean {
    const cached = this.cache.get(mediaId)
    if (!cached || cached.isExtracting) return false
    if (!priorityRange && targetFrameCount === undefined && targetFrameIndices === undefined)
      return false
    if (duration <= 0) return false

    const totalFrames = Math.ceil(duration * FRAME_RATE)
    const normalizedPriorityRange = this.normalizePriorityRange(
      priorityRange ?? undefined,
      totalFrames,
    )
    return this.needsRefinementForTarget(
      mediaId,
      cached.frames,
      totalFrames,
      normalizedPriorityRange,
      targetFrameCount,
      targetFrameIndices,
    )
  }

  async prewarmPriorityWindow(
    mediaId: string,
    source: Blob,
    duration: number,
    priorityWindow: PriorityTimeWindow,
  ): Promise<void> {
    if (duration <= 0) {
      return
    }

    const totalFrames = Math.ceil(duration * FRAME_RATE)
    if (totalFrames <= 0) {
      return
    }

    const startIndex = Math.max(0, Math.floor(priorityWindow.startTime))
    const endIndex = Math.max(startIndex + 1, Math.ceil(priorityWindow.endTime))
    const normalizedPriorityRange = this.normalizePriorityRange(
      { startIndex, endIndex },
      totalFrames,
    )
    if (!normalizedPriorityRange) {
      return
    }

    const cached = this.cache.get(mediaId)
    if (cached?.isExtracting) {
      return
    }
    if (
      cached?.isComplete &&
      !this.needsRefinementForRange(mediaId, cached.frames, totalFrames, normalizedPriorityRange)
    ) {
      return
    }

    const stored = cached
      ? {
          frames: cached.frames,
          existingIndices: cached.frames.map((frame) => frame.index),
        }
      : await filmstripStorage.load(mediaId)

    const existingFrames = stored?.frames ?? []
    const existingIndices = stored?.existingIndices ?? []
    const needsWarmup =
      existingFrames.length === 0 ||
      this.needsRefinementForRange(mediaId, existingFrames, totalFrames, normalizedPriorityRange)
    if (!needsWarmup) {
      return
    }

    if (this.pendingExtractions.has(mediaId) || this.loadingPromises.has(mediaId)) {
      return
    }

    const blobUrl = URL.createObjectURL(source)
    // Register so the worker-dispatch path (`startExtraction` → postMessage)
    // can look the blob up synchronously via `getObjectUrlBlob(blobUrl)` and
    // ship it to the worker as `fallbackBlob`. Without this, the worker has
    // neither `sourceMetadata` (no opfsPath is known at import time yet)
    // nor `fallbackBlob`, so mediabunny's input-source factory falls through
    // to `new UrlSource(blobUrl)` — which then calls `fetch(blobUrl)` from
    // the worker context and occasionally trips "Failed to fetch" retries.
    // Registering here keeps the BlobSource path hot and silent.
    registerObjectUrl(blobUrl, source)
    let cleanedUp = false
    let needsDeferredUnsubscribe = false
    let unsubscribe: (() => void) | null = null
    const cleanup = () => {
      if (cleanedUp) {
        return
      }
      cleanedUp = true
      if (unsubscribe) {
        unsubscribe()
      } else {
        needsDeferredUnsubscribe = true
      }
      unregisterObjectUrl(blobUrl)
      URL.revokeObjectURL(blobUrl)
    }

    try {
      this.startExtraction(
        mediaId,
        blobUrl,
        duration,
        existingIndices,
        existingFrames,
        undefined,
        false,
        normalizedPriorityRange,
        { priorityOnly: true },
      )

      unsubscribe = this.subscribe(mediaId, (filmstrip) => {
        if (!filmstrip.isExtracting) {
          cleanup()
        }
      })

      if (needsDeferredUnsubscribe && unsubscribe) {
        unsubscribe()
        unsubscribe = null
      }

      const current = this.cache.get(mediaId)
      if (current && !current.isExtracting) {
        cleanup()
      }
    } catch (error) {
      cleanup()
      throw error
    }
  }

  /**
   * Subscribe to filmstrip updates
   */
  subscribe(mediaId: string, callback: FilmstripUpdateCallback): () => void {
    // Active interest in any filmstrip is the cue to prewarm the worker pool.
    // Idempotent — only the first call does work.
    this.prewarm()
    this.clearIdleEvictionTimer(mediaId)
    if (!this.updateCallbacks.has(mediaId)) {
      this.updateCallbacks.set(mediaId, new Set())
    }
    this.updateCallbacks.get(mediaId)!.add(callback)

    // Immediately call with current state if available
    const current = this.cache.get(mediaId)
    if (current) {
      this.touchCacheEntry(mediaId)
      callback(current)
    }

    return () => {
      const callbacks = this.updateCallbacks.get(mediaId)
      if (callbacks) {
        callbacks.delete(callback)
        if (callbacks.size === 0) {
          this.updateCallbacks.delete(mediaId)
          this.scheduleIdleEviction(mediaId)
        }
      }
    }
  }

  private notifyUpdate(mediaId: string, filmstrip: Filmstrip): void {
    this.clearIdleEvictionTimer(mediaId)
    this.closeReplacedBitmapFrames(this.cache.get(mediaId), filmstrip)
    this.cache.set(mediaId, filmstrip)
    this.updateCacheMeta(mediaId, filmstrip)
    this.enforceMemoryBudget()
    const callbacks = this.updateCallbacks.get(mediaId)
    if (callbacks) {
      for (const callback of callbacks) {
        callback(filmstrip)
      }
    }
    if (!this.hasSubscribers(mediaId) && !filmstrip.isExtracting) {
      this.scheduleIdleEviction(mediaId)
    }
  }

  /**
   * Get filmstrip - loads from storage and starts extraction if needed
   */
  async getFilmstrip(
    mediaId: string,
    blobUrl: string,
    duration: number,
    onProgress?: (progress: number) => void,
    priorityRange?: PriorityFrameRange,
    options?: FilmstripLoadOptions,
  ): Promise<Filmstrip> {
    this.clearIdleEvictionTimer(mediaId)
    const totalFrames = Math.ceil(duration * FRAME_RATE)
    const normalizedPriorityRange = this.normalizePriorityRange(priorityRange, totalFrames)
    const normalizedTargetFrameCount = this.normalizeTargetFrameCount(options?.targetFrameCount)
    const normalizedTargetFrameIndices = this.normalizeTargetFrameIndices(
      totalFrames,
      options?.targetFrameIndices,
    )

    // Return cached if complete
    const cached = this.cache.get(mediaId)
    if (cached?.isComplete && !cached.isExtracting) {
      const needsRefinement = this.needsRefinementForTarget(
        mediaId,
        cached.frames,
        totalFrames,
        normalizedPriorityRange,
        normalizedTargetFrameCount,
        normalizedTargetFrameIndices,
      )
      if (!needsRefinement) {
        this.touchCacheEntry(mediaId)
        return cached
      }

      // Kick off a focused refinement pass for the active priority window.
      const existingIndices = cached.frames.map((frame) => frame.index)
      this.startExtraction(
        mediaId,
        blobUrl,
        duration,
        existingIndices,
        cached.frames,
        onProgress,
        false,
        normalizedPriorityRange ?? undefined,
        {
          priorityOnly: true,
          targetFrameCount: normalizedTargetFrameCount ?? undefined,
          targetFrameIndices: normalizedTargetFrameIndices,
        },
      )

      const refining = { ...cached, isExtracting: true }
      this.notifyUpdate(mediaId, refining)
      return refining
    }

    const pending = this.pendingExtractions.get(mediaId)
    if (pending) {
      const nextTotalFrames = Math.ceil(duration * FRAME_RATE)
      const nextPriorityRange = this.normalizePriorityRange(
        priorityRange ?? pending.priorityRange ?? undefined,
        nextTotalFrames,
      )
      const nextTargetFrameCount = this.normalizeTargetFrameCount(options?.targetFrameCount)
      const nextTargetFrameIndices = this.normalizeTargetFrameIndices(
        nextTotalFrames,
        options?.targetFrameIndices,
      )
      // Public getFilmstrip() requests are full preparation requests. If they
      // arrive while an import-time priority warmup is pending, promote the
      // work to the full target instead of resolving on the warm subset.
      const nextPriorityOnly = false
      const nextTargetIndices = this.buildTargetIndices(
        nextTotalFrames,
        nextPriorityRange,
        nextTargetFrameCount,
        nextTargetFrameIndices,
      )
      const nextOnProgress = onProgress ?? pending.onProgress
      const targetCountChanged =
        nextTargetFrameIndices.length === 0 && pending.targetFrameCount !== nextTargetFrameCount
      const canMergeExactTargets =
        pending.blobUrl === blobUrl &&
        pending.totalFrames === nextTotalFrames &&
        pending.priorityOnly === nextPriorityOnly &&
        pending.requestedFrameIndices !== null &&
        nextTargetFrameIndices.length > 0
      const needsRestart =
        pending.blobUrl !== blobUrl ||
        pending.totalFrames !== nextTotalFrames ||
        pending.priorityOnly !== nextPriorityOnly ||
        targetCountChanged ||
        !this.isExactTargetMatch(pending.requestedFrameIndices ?? [], nextTargetFrameIndices) ||
        !this.isExactTargetMatch(pending.targetIndices, nextTargetIndices)

      if (needsRestart && canMergeExactTargets) {
        const previousTargetSet = new Set(pending.targetIndices)
        const mergedTargetIndices = this.normalizeTargetFrameIndices(nextTotalFrames, [
          ...pending.targetIndices,
          ...nextTargetIndices,
        ])
        const mergedPriorityRange = this.mergePriorityRanges(
          pending.priorityRange,
          nextPriorityRange,
        )
        const alreadySatisfied = new Set<number>([
          ...pending.skipIndices,
          ...pending.extractedFrames.keys(),
          ...pending.unavailableTargetIndices,
        ])
        const addedTargetIndices = mergedTargetIndices.filter(
          (index) => !previousTargetSet.has(index),
        )

        pending.targetIndices = mergedTargetIndices
        pending.requestedFrameIndices = mergedTargetIndices
        pending.targetFrameCount = null
        pending.priorityRange = mergedPriorityRange
        pending.persistCompleteToStorage = false
        pending.progressFrames = Math.max(1, mergedTargetIndices.length)
        pending.onProgress = nextOnProgress
        pending.metrics.targetFrames = mergedTargetIndices.length
        pending.metrics.existingTargetFrames += addedTargetIndices.reduce(
          (count, index) => (alreadySatisfied.has(index) ? count + 1 : count),
          0,
        )
        pending.metrics.framesToExtract += addedTargetIndices.reduce(
          (count, index) => (alreadySatisfied.has(index) ? count : count + 1),
          0,
        )
        pending.metrics.priorityFrames = this.buildPriorityIndices(
          nextTotalFrames,
          mergedPriorityRange,
        ).length

        // A queued extraction has not dispatched its phase targets yet, so it
        // can absorb the union directly without needing a follow-up phase.
        if (!this.activeExtractions.has(mediaId) && pending.workers.length === 0) {
          pending.phaseTargetIndices = [...mergedTargetIndices]
          this.extractionQueue.sort((a, b) => this.getQueueScore(a) - this.getQueueScore(b))
        }
      } else if (needsRestart) {
        const currentFrames = Array.from(pending.extractedFrames.values()).sort(
          (a, b) => a.index - b.index,
        )
        const skipIndices = Array.from(
          new Set([...pending.skipIndices, ...currentFrames.map((frame) => frame.index)]),
        )
        const forceSingleWorker = pending.forceSingleWorker
        const pendingOnProgress = nextOnProgress

        this.finalizeExtractionMetrics(pending.metrics, 'aborted', currentFrames.length)
        this.cleanupExtraction(mediaId)
        this.startExtraction(
          mediaId,
          blobUrl,
          duration,
          skipIndices,
          currentFrames,
          pendingOnProgress,
          forceSingleWorker,
          nextPriorityRange ?? undefined,
          {
            priorityOnly: nextPriorityOnly,
            targetFrameCount: nextTargetFrameCount ?? undefined,
            targetFrameIndices: nextTargetFrameIndices,
          },
        )
      } else {
        pending.onProgress = nextOnProgress
      }

      const current = this.cache.get(mediaId)
      if (current && !current.isExtracting) {
        this.touchCacheEntry(mediaId)
        return current
      }

      return this.waitForSettledFilmstrip(mediaId)
    }

    // Check for pending load
    const loading = this.loadingPromises.get(mediaId)
    if (loading) {
      return loading
    }

    const promise = this.loadAndExtract(
      mediaId,
      blobUrl,
      duration,
      onProgress,
      normalizedPriorityRange ?? undefined,
      {
        targetFrameCount: normalizedTargetFrameCount ?? undefined,
        targetFrameIndices: normalizedTargetFrameIndices,
      },
    )
    this.loadingPromises.set(mediaId, promise)

    try {
      return await promise
    } finally {
      this.loadingPromises.delete(mediaId)
    }
  }

  private async loadAndExtract(
    mediaId: string,
    blobUrl: string,
    duration: number,
    onProgress?: (progress: number) => void,
    priorityRange?: PriorityFrameRange,
    options?: FilmstripLoadOptions,
  ): Promise<Filmstrip> {
    // If a disk hydration is already in flight or just completed, reuse those
    // frames instead of re-reading the OPFS directory. The in-memory cache is
    // populated by loadFromDisk via notifyUpdate.
    const tokenAtStart = this.currentGenerationToken(mediaId)
    await this.diskHydrationPromises.get(mediaId)?.catch(() => undefined)
    if (this.currentGenerationToken(mediaId) !== tokenAtStart) {
      return { frames: [], isComplete: false, isExtracting: false, progress: 0 }
    }
    const cachedAfterHydration = this.cache.get(mediaId)
    if (cachedAfterHydration?.isComplete && !cachedAfterHydration.isExtracting) {
      return cachedAfterHydration
    }

    // Try loading from storage when we haven't already
    const stored = cachedAfterHydration?.frames.length
      ? {
          metadata: {
            width: FILMSTRIP_EXTRACT_WIDTH,
            height: FILMSTRIP_EXTRACT_HEIGHT,
            isComplete: cachedAfterHydration.isComplete,
            frameCount: cachedAfterHydration.frames.length,
          },
          frames: cachedAfterHydration.frames,
          existingIndices: cachedAfterHydration.frames.map((frame) => frame.index),
        }
      : await filmstripStorage.load(mediaId)
    if (this.currentGenerationToken(mediaId) !== tokenAtStart) {
      return { frames: [], isComplete: false, isExtracting: false, progress: 0 }
    }

    if (stored?.metadata.isComplete) {
      // Complete - return immediately
      const filmstrip: Filmstrip = {
        frames: stored.frames,
        isComplete: true,
        isExtracting: false,
        progress: 100,
      }
      this.notifyUpdate(mediaId, filmstrip)
      return filmstrip
    }

    // Notify with existing frames (if any)
    const existingFrames = stored?.frames || []
    const existingIndices = stored?.existingIndices || []
    const totalFrames = Math.ceil(duration * FRAME_RATE)
    const targetIndices = this.buildTargetIndices(
      totalFrames,
      priorityRange ?? null,
      options?.targetFrameCount,
      options?.targetFrameIndices,
    )
    const targetSet = new Set(targetIndices)
    const existingTargetCount = existingFrames.reduce(
      (count, frame) => (targetSet.has(frame.index) ? count + 1 : count),
      0,
    )

    const initialFilmstrip: Filmstrip = {
      frames: existingFrames,
      isComplete: false,
      isExtracting: true,
      progress:
        targetIndices.length > 0
          ? Math.round((existingTargetCount / targetIndices.length) * 100)
          : 0,
    }
    this.notifyUpdate(mediaId, initialFilmstrip)

    // Start extraction (pass existing frames to avoid reloading)
    this.startExtraction(
      mediaId,
      blobUrl,
      duration,
      existingIndices,
      existingFrames,
      onProgress,
      false,
      priorityRange,
      {
        targetFrameCount: options?.targetFrameCount,
        targetFrameIndices: options?.targetFrameIndices,
      },
    )

    return this.waitForSettledFilmstrip(mediaId)
  }

  private startExtraction(
    mediaId: string,
    blobUrl: string,
    duration: number,
    skipIndices: number[],
    existingFrames: FilmstripFrame[],
    onProgress?: (progress: number) => void,
    forceSingleWorker = false,
    priorityRange?: PriorityFrameRange,
    options?: StartExtractionOptions,
  ): void {
    // Check if already extracting
    if (this.pendingExtractions.has(mediaId)) {
      return
    }

    // Calculate total frames and worker count
    const totalFrames = Math.ceil(duration * FRAME_RATE)
    const skipSet = new Set(skipIndices)
    const normalizedPriorityRange = this.normalizePriorityRange(priorityRange, totalFrames)
    const requestedPriorityOnly = options?.priorityOnly ?? false
    const normalizedTargetFrameCount = this.normalizeTargetFrameCount(options?.targetFrameCount)
    const normalizedTargetFrameIndices = this.normalizeTargetFrameIndices(
      totalFrames,
      options?.targetFrameIndices,
    )
    const targetIndices = requestedPriorityOnly
      ? this.buildPriorityTargetIndices(
          totalFrames,
          normalizedPriorityRange,
          normalizedTargetFrameIndices,
        )
      : this.buildTargetIndices(
          totalFrames,
          normalizedPriorityRange,
          normalizedTargetFrameCount,
          normalizedTargetFrameIndices,
        )
    const persistCompleteToStorage =
      normalizedTargetFrameIndices.length === 0 &&
      !requestedPriorityOnly &&
      this.isExactTargetMatch(
        targetIndices,
        this.buildTargetIndices(totalFrames, normalizedPriorityRange),
      )
    const existingTargetCount = targetIndices.reduce(
      (count, index) => (skipSet.has(index) ? count + 1 : count),
      0,
    )
    const framesToExtract = Math.max(0, targetIndices.length - existingTargetCount)

    // Initialize with existing frames
    const extractedFrames = new Map<number, FilmstripFrame>()
    for (const frame of existingFrames) {
      extractedFrames.set(frame.index, frame)
    }

    // Create pending extraction state
    const pending: PendingExtraction = {
      mediaId,
      blobUrl,
      duration,
      skipIndices,
      priorityRange: normalizedPriorityRange,
      forceSingleWorker,
      fallbackAttempted: false,
      isVideoFallback: false,
      workers: [],
      totalFrames,
      progressFrames: Math.max(1, targetIndices.length),
      targetIndices,
      phaseTargetIndices: [...targetIndices],
      targetFrameCount: normalizedTargetFrameCount,
      requestedFrameIndices:
        normalizedTargetFrameIndices.length > 0 ? normalizedTargetFrameIndices : null,
      unavailableTargetIndices: new Set(),
      priorityOnly: requestedPriorityOnly,
      persistCompleteToStorage,
      completedWorkers: 0,
      onProgress,
      extractedFrames,
      lastNotifyAt: 0,
      lastNotifiedFrameCount: existingTargetCount,
      metrics: this.createExtractionMetrics(
        mediaId,
        totalFrames,
        targetIndices,
        existingTargetCount,
        normalizedPriorityRange,
      ),
    }
    this.pendingExtractions.set(mediaId, pending)

    if (framesToExtract === 0) {
      this.metrics.noteExtractionStarted()
      const targetFrames = [...existingFrames].sort((a, b) => a.index - b.index)
      const settled = this.buildSettledFilmstrip(pending, targetFrames)
      if (settled.isComplete && this.shouldPersistCompletionMetadata(pending)) {
        void filmstripStorage
          .saveMetadata(mediaId, {
            width: FILMSTRIP_EXTRACT_WIDTH,
            height: FILMSTRIP_EXTRACT_HEIGHT,
            isComplete: true,
            frameCount: targetFrames.length,
          })
          .catch((error) => {
            logger.warn(`Failed to persist completion metadata for ${mediaId}:`, error)
          })
      }
      this.notifyUpdate(mediaId, settled)
      onProgress?.(settled.progress)
      this.finalizeExtractionMetrics(pending.metrics, 'completed', targetFrames.length)
      this.cleanupExtraction(mediaId)
      return
    }

    this.metrics.noteExtractionStarted()

    this.enforceMemoryBudget()
    this.enqueueExtraction(mediaId)
  }

  private enqueueExtraction(mediaId: string): void {
    this.enforceMemoryBudget()
    if (this.activeExtractions.has(mediaId)) {
      return
    }

    if (this.extractionQueue.includes(mediaId)) {
      return
    }

    if (this.activeExtractions.size >= this.getMaxConcurrentExtractions()) {
      this.extractionQueue.push(mediaId)
      this.extractionQueue.sort((a, b) => this.getQueueScore(a) - this.getQueueScore(b))
      logger.debug(`Queued filmstrip extraction for ${mediaId}`)
      return
    }

    this.activeExtractions.add(mediaId)
    this.startPendingExtraction(mediaId)
  }

  private startNextQueuedExtraction(): void {
    if (this.activeExtractions.size >= this.getMaxConcurrentExtractions()) {
      return
    }

    while (this.extractionQueue.length > 0) {
      const nextMediaId = this.extractionQueue.shift()
      if (!nextMediaId) {
        return
      }

      if (!this.pendingExtractions.has(nextMediaId)) {
        continue
      }

      this.activeExtractions.add(nextMediaId)
      this.startPendingExtraction(nextMediaId)
      return
    }
  }

  private startPendingExtraction(mediaId: string): void {
    const pending = this.pendingExtractions.get(mediaId)
    if (!pending) {
      this.activeExtractions.delete(mediaId)
      this.startNextQueuedExtraction()
      return
    }

    this.enforceMemoryBudget()
    if (this.isHardMemoryPressure() && !this.hasSubscribers(mediaId)) {
      logger.debug('Deferring filmstrip extraction under hard memory pressure (no subscribers)', {
        mediaId,
        cacheBytes: this.cacheBytes,
        usedHeapBytes: this.getUsedJsHeapBytes(),
      })
      const frames = Array.from(pending.extractedFrames.values()).sort((a, b) => a.index - b.index)
      const targetSet = new Set(pending.targetIndices)
      const extractedTargetCount = frames.reduce(
        (count, frame) => (targetSet.has(frame.index) ? count + 1 : count),
        0,
      )
      const progress =
        pending.progressFrames > 0
          ? Math.min(99, Math.round((extractedTargetCount / pending.progressFrames) * 100))
          : 0
      this.notifyUpdate(mediaId, {
        frames,
        isComplete: false,
        isExtracting: false,
        progress,
      })
      this.finalizeExtractionMetrics(pending.metrics, 'aborted', pending.extractedFrames.size)
      this.cleanupExtraction(mediaId)
      return
    }

    if (pending.isVideoFallback) {
      void this.extractWithVideoElement(mediaId)
      return
    }

    this.startWorkerExtraction(pending)
  }

  private normalizePriorityRange(
    priorityRange: PriorityFrameRange | undefined,
    totalFrames: number,
  ): PriorityFrameRange | null {
    if (!priorityRange || totalFrames <= 0) return null

    const startIndex = Math.max(0, Math.min(totalFrames - 1, priorityRange.startIndex))
    const endIndex = Math.max(startIndex + 1, Math.min(totalFrames, priorityRange.endIndex))

    return { startIndex, endIndex }
  }

  private getPriorityIndicesForRange(
    pending: PendingExtraction,
    rangeStart: number,
    rangeEnd: number,
    rangeSkipIndices: number[],
  ): number[] {
    if (!pending.priorityRange) return []

    const start = Math.max(rangeStart, pending.priorityRange.startIndex)
    const end = Math.min(rangeEnd, pending.priorityRange.endIndex)
    if (end <= start) return []

    const skipSet = new Set(rangeSkipIndices)
    const indices: number[] = []
    for (let i = start; i < end; i++) {
      if (!skipSet.has(i)) {
        indices.push(i)
      }
    }
    return indices
  }

  private startWorkerExtraction(pending: PendingExtraction): void {
    this.enforceMemoryBudget()
    void this.runNativeExtraction(pending)
  }

  private async runNativeExtraction(pending: PendingExtraction): Promise<void> {
    const { mediaId, skipIndices, phaseTargetIndices } = pending
    const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
    const diskPath = this.mediaPathResolver?.(mediaId)

    if (!mediaBridge || !diskPath) {
      this.handleWorkerError(mediaId, 'Native media bridge or disk path missing for filmstrip')
      return
    }

    const skipSet = new Set(skipIndices)
    const knownUnavailable = this.unavailableIndicesByMedia.get(mediaId)
    if (knownUnavailable) {
      for (const idx of knownUnavailable) {
        pending.unavailableTargetIndices.add(idx)
      }
    }
    const missingIndices = [...phaseTargetIndices]
      .filter((idx) => !skipSet.has(idx) && !pending.unavailableTargetIndices.has(idx))
      .sort((a, b) => a - b)

    if (missingIndices.length === 0) {
      const finalFrames = Array.from(pending.extractedFrames.values()).sort(
        (a, b) => a.index - b.index,
      )
      if (this.continueExpandedTargetExtraction(pending, finalFrames)) {
        return
      }
      const settled = this.buildSettledFilmstrip(pending, finalFrames)
      this.notifyUpdate(mediaId, settled)
      pending.onProgress?.(settled.progress)
      this.finalizeExtractionMetrics(pending.metrics, 'completed', finalFrames.length)
      this.cleanupExtraction(mediaId)
      return
    }

    const tokenAtStart = this.currentGenerationToken(mediaId)
    try {
      const timestamps = missingIndices.map((idx) => idx / FRAME_RATE)
      const tiles = await mediaBridge.extractFilmstrip(
        mediaId,
        diskPath,
        timestamps,
        FILMSTRIP_EXTRACT_WIDTH,
        FILMSTRIP_EXTRACT_HEIGHT,
      )
      if (
        this.pendingExtractions.get(mediaId) !== pending ||
        this.currentGenerationToken(mediaId) !== tokenAtStart
      ) {
        return
      }

      const unmatchedIndices = new Set(missingIndices)
      for (const tile of tiles) {
        let bestIndex: number | null = null
        let bestDelta = Number.POSITIVE_INFINITY
        for (const idx of unmatchedIndices) {
          const delta = Math.abs(idx / FRAME_RATE - tile.timestamp)
          if (delta < bestDelta) {
            bestDelta = delta
            bestIndex = idx
          }
        }
        if (bestIndex === null) continue
        unmatchedIndices.delete(bestIndex)
        pending.extractedFrames.set(bestIndex, {
          index: bestIndex,
          timestamp: tile.timestamp,
          url: tile.url,
          byteSize: tile.width * tile.height * 4,
        })
        this.noteFirstFrame(pending.metrics)
      }

      if (unmatchedIndices.size > 0) {
        let unavailableSet = this.unavailableIndicesByMedia.get(mediaId)
        if (!unavailableSet) {
          unavailableSet = new Set<number>()
          this.unavailableIndicesByMedia.set(mediaId, unavailableSet)
        }
        for (const missingIdx of unmatchedIndices) {
          pending.unavailableTargetIndices.add(missingIdx)
          unavailableSet.add(missingIdx)
        }
      }

      const finalFrames = Array.from(pending.extractedFrames.values()).sort(
        (a, b) => a.index - b.index,
      )
      if (this.continueExpandedTargetExtraction(pending, finalFrames)) {
        return
      }
      const settled = this.buildSettledFilmstrip(pending, finalFrames)
      this.notifyUpdate(mediaId, settled)
      pending.onProgress?.(settled.progress)
      this.finalizeExtractionMetrics(pending.metrics, 'completed', finalFrames.length)
      this.cleanupExtraction(mediaId)
      logger.info(`Native filmstrip ${mediaId} complete: ${finalFrames.length} frames`)
    } catch (error) {
      if (
        this.pendingExtractions.get(mediaId) !== pending ||
        this.currentGenerationToken(mediaId) !== tokenAtStart
      ) {
        return
      }
      const message = error instanceof Error ? error.message : String(error)
      logger.warn(`Native filmstrip extraction failed for ${mediaId}:`, message)
      this.handleWorkerError(mediaId, message)
    }
  }

  private shouldRetryWithSingleWorker(error: string): boolean {
    const normalized = error.toLowerCase()
    return (
      normalized.includes('key frame is required after configure() or flush()') ||
      normalized.includes("marked as type `key` but wasn't a key frame")
    )
  }

  private startVideoElementFallback(
    mediaId: string,
    blobUrl: string,
    duration: number,
    skipIndices: number[],
    existingFrames: FilmstripFrame[],
    onProgress?: (progress: number) => void,
    priorityRange?: PriorityFrameRange,
    options?: StartExtractionOptions,
  ): void {
    if (this.pendingExtractions.has(mediaId)) {
      return
    }

    const totalFrames = Math.ceil(duration * FRAME_RATE)
    const normalizedPriorityRange = this.normalizePriorityRange(priorityRange, totalFrames)
    const requestedPriorityOnly = options?.priorityOnly ?? false
    const normalizedTargetFrameCount = this.normalizeTargetFrameCount(options?.targetFrameCount)
    const normalizedTargetFrameIndices = this.normalizeTargetFrameIndices(
      totalFrames,
      options?.targetFrameIndices,
    )
    const targetIndices = requestedPriorityOnly
      ? this.buildPriorityTargetIndices(
          totalFrames,
          normalizedPriorityRange,
          normalizedTargetFrameIndices,
        )
      : this.buildTargetIndices(
          totalFrames,
          normalizedPriorityRange,
          normalizedTargetFrameCount,
          normalizedTargetFrameIndices,
        )
    const persistCompleteToStorage =
      normalizedTargetFrameIndices.length === 0 &&
      !requestedPriorityOnly &&
      this.isExactTargetMatch(
        targetIndices,
        this.buildTargetIndices(totalFrames, normalizedPriorityRange),
      )
    const targetSet = new Set(targetIndices)
    const existingTargetCount = existingFrames.reduce(
      (count, frame) => (targetSet.has(frame.index) ? count + 1 : count),
      0,
    )
    const extractedFrames = new Map<number, FilmstripFrame>()
    for (const frame of existingFrames) {
      extractedFrames.set(frame.index, frame)
    }

    const pending: PendingExtraction = {
      mediaId,
      blobUrl,
      duration,
      skipIndices,
      priorityRange: normalizedPriorityRange,
      forceSingleWorker: true,
      fallbackAttempted: true,
      isVideoFallback: true,
      workers: [],
      totalFrames,
      progressFrames: Math.max(1, targetIndices.length),
      targetIndices,
      phaseTargetIndices: [...targetIndices],
      targetFrameCount: normalizedTargetFrameCount,
      requestedFrameIndices:
        normalizedTargetFrameIndices.length > 0 ? normalizedTargetFrameIndices : null,
      unavailableTargetIndices: new Set(),
      priorityOnly: requestedPriorityOnly,
      persistCompleteToStorage,
      completedWorkers: 0,
      onProgress,
      extractedFrames,
      lastNotifyAt: 0,
      lastNotifiedFrameCount: existingTargetCount,
      metrics: this.createExtractionMetrics(
        mediaId,
        totalFrames,
        targetIndices,
        existingTargetCount,
        normalizedPriorityRange,
      ),
    }
    pending.metrics.usedVideoFallback = true

    this.pendingExtractions.set(mediaId, pending)
    this.metrics.noteExtractionStarted()
    logger.warn(`Falling back to HTMLVideoElement extraction for ${mediaId}`)

    this.enqueueExtraction(mediaId)
  }

  private async extractWithVideoElement(mediaId: string): Promise<void> {
    const pending = this.pendingExtractions.get(mediaId)
    if (!pending || !pending.isVideoFallback) return

    const video = document.createElement('video')
    video.preload = 'auto'
    video.muted = true
    video.playsInline = true

    try {
      video.src = pending.blobUrl
      await new Promise<void>((resolve, reject) => {
        const onLoaded = () => {
          video.removeEventListener('loadedmetadata', onLoaded)
          video.removeEventListener('error', onError)
          resolve()
        }
        const onError = () => {
          video.removeEventListener('loadedmetadata', onLoaded)
          video.removeEventListener('error', onError)
          reject(new Error('Failed to load video metadata for filmstrip fallback'))
        }
        video.addEventListener('loadedmetadata', onLoaded, { once: true })
        video.addEventListener('error', onError, { once: true })
      })

      const canvas = document.createElement('canvas')
      const frameSize = fitFilmstripFrameSize(
        video.videoWidth,
        video.videoHeight,
        FILMSTRIP_EXTRACT_WIDTH,
        FILMSTRIP_EXTRACT_HEIGHT,
      )
      canvas.width = frameSize.width
      canvas.height = frameSize.height
      const ctx = canvas.getContext('2d')
      if (!ctx) {
        throw new Error('Failed to create canvas context for filmstrip fallback')
      }

      const totalFrames = pending.totalFrames
      const targetIndices = pending.phaseTargetIndices
      const targetSet = new Set(targetIndices)
      const skipSet = new Set<number>()
      for (const index of pending.skipIndices) {
        if (targetSet.has(index)) skipSet.add(index)
      }
      for (const index of pending.extractedFrames.keys()) {
        if (targetSet.has(index)) skipSet.add(index)
      }
      const totalTargetFrames = Math.max(1, targetIndices.length)
      let extractedTargetCount = skipSet.size

      await filmstripStorage.saveMetadata(mediaId, {
        width: FILMSTRIP_EXTRACT_WIDTH,
        height: FILMSTRIP_EXTRACT_HEIGHT,
        isComplete: false,
        frameCount: skipSet.size,
      })

      const priorityIndices = this.getPriorityIndicesForRange(
        pending,
        0,
        totalFrames,
        Array.from(skipSet),
      ).filter((index) => targetSet.has(index))
      const prioritySet = new Set(priorityIndices)
      const extractionOrder = [
        ...priorityIndices,
        ...targetIndices.filter((index) => !skipSet.has(index) && !prioritySet.has(index)),
      ]

      for (const i of extractionOrder) {
        const currentPending = this.pendingExtractions.get(mediaId)
        if (!currentPending || !currentPending.isVideoFallback) {
          return
        }

        const maxSeekTime = Math.max(0, video.duration - 0.01)
        const targetTime = Math.min(i / FRAME_RATE, maxSeekTime)

        await this.seekVideo(video, targetTime)
        ctx.clearRect(0, 0, canvas.width, canvas.height)
        ctx.drawImage(video, 0, 0, canvas.width, canvas.height)

        const blob = await this.canvasToBlob(canvas)
        await filmstripStorage.saveFrameBlob(mediaId, i, blob)

        const frame = await filmstripStorage.loadSingleFrame(mediaId, i)
        if (frame) {
          currentPending.extractedFrames.set(i, frame)
          this.noteFirstFrame(currentPending.metrics)
          extractedTargetCount++
        }

        const overallProgress = Math.round((extractedTargetCount / totalTargetFrames) * 100)
        currentPending.onProgress?.(overallProgress)

        if (
          extractedTargetCount <= 3 ||
          extractedTargetCount % 10 === 0 ||
          extractedTargetCount === totalTargetFrames
        ) {
          const frames = Array.from(currentPending.extractedFrames.values()).sort(
            (a, b) => a.index - b.index,
          )
          this.notifyUpdate(mediaId, {
            frames,
            isComplete: false,
            isExtracting: true,
            progress: overallProgress,
          })
        }
      }

      const finishedPending = this.pendingExtractions.get(mediaId)
      if (!finishedPending || !finishedPending.isVideoFallback) {
        return
      }

      let finalFrames = Array.from(finishedPending.extractedFrames.values()).sort(
        (a, b) => a.index - b.index,
      )
      if (this.continueExpandedTargetExtraction(finishedPending, finalFrames)) {
        return
      }
      let settled = this.buildSettledFilmstrip(finishedPending, finalFrames)
      await filmstripStorage.saveMetadata(mediaId, {
        width: FILMSTRIP_EXTRACT_WIDTH,
        height: FILMSTRIP_EXTRACT_HEIGHT,
        isComplete: settled.isComplete && this.shouldPersistCompletionMetadata(finishedPending),
        frameCount: finishedPending.extractedFrames.size,
      })

      if (this.pendingExtractions.get(mediaId) !== finishedPending) {
        return
      }
      finalFrames = Array.from(finishedPending.extractedFrames.values()).sort(
        (a, b) => a.index - b.index,
      )
      if (this.continueExpandedTargetExtraction(finishedPending, finalFrames)) {
        return
      }
      settled = this.buildSettledFilmstrip(finishedPending, finalFrames)

      this.notifyUpdate(mediaId, settled)
      finishedPending.onProgress?.(settled.progress)
      this.finalizeExtractionMetrics(finishedPending.metrics, 'completed', finalFrames.length)
      this.cleanupExtraction(mediaId)
      logger.info(
        `Filmstrip ${mediaId} ${settled.isComplete ? 'complete' : 'prewarmed'} via video fallback: ${finalFrames.length} frames`,
      )
    } catch (error) {
      logger.error(`Video fallback extraction failed for ${mediaId}:`, error)

      const currentPending = this.pendingExtractions.get(mediaId)
      const frames = currentPending
        ? Array.from(currentPending.extractedFrames.values()).sort((a, b) => a.index - b.index)
        : []

      this.notifyUpdate(mediaId, {
        frames,
        isComplete: false,
        isExtracting: false,
        progress: 0,
      })
      if (currentPending) {
        this.finalizeExtractionMetrics(currentPending.metrics, 'failed', frames.length)
      }
      this.cleanupExtraction(mediaId)
    } finally {
      video.pause()
      video.removeAttribute('src')
      video.load()
    }
  }

  private async seekVideo(video: HTMLVideoElement, targetTime: number): Promise<void> {
    const clamped = Math.max(0, targetTime)
    if (Math.abs(video.currentTime - clamped) < 0.001) {
      return
    }

    await new Promise<void>((resolve, reject) => {
      const onSeeked = () => {
        video.removeEventListener('seeked', onSeeked)
        video.removeEventListener('error', onError)
        resolve()
      }
      const onError = () => {
        video.removeEventListener('seeked', onSeeked)
        video.removeEventListener('error', onError)
        reject(new Error('Video seek failed during filmstrip fallback'))
      }

      video.addEventListener('seeked', onSeeked, { once: true })
      video.addEventListener('error', onError, { once: true })
      video.currentTime = clamped
    })
  }

  private canvasToBlob(canvas: HTMLCanvasElement): Promise<Blob> {
    return new Promise((resolve, reject) => {
      canvas.toBlob(
        (blob) => {
          if (blob) {
            resolve(blob)
            return
          }
          reject(new Error('Failed to convert filmstrip fallback canvas to blob'))
        },
        IMAGE_FORMAT,
        IMAGE_QUALITY,
      )
    })
  }

  private handleWorkerError(mediaId: string, error = ''): void {
    const pending = this.pendingExtractions.get(mediaId)
    if (!pending) return

    // Keep any frames we have
    const currentFrames = Array.from(pending.extractedFrames.values()).sort(
      (a, b) => a.index - b.index,
    )

    if (
      !pending.forceSingleWorker &&
      !pending.fallbackAttempted &&
      this.shouldRetryWithSingleWorker(error)
    ) {
      logger.warn(`Retrying filmstrip extraction for ${mediaId} with a single worker`)

      const skipIndices = Array.from(
        new Set([...pending.skipIndices, ...currentFrames.map((frame) => frame.index)]),
      )

      pending.fallbackAttempted = true
      this.finalizeExtractionMetrics(pending.metrics, 'failed', currentFrames.length)
      this.cleanupExtraction(mediaId)
      this.startExtraction(
        mediaId,
        pending.blobUrl,
        pending.duration,
        skipIndices,
        currentFrames,
        pending.onProgress,
        true,
        pending.priorityRange ?? undefined,
        {
          priorityOnly: pending.priorityOnly,
          targetFrameCount: pending.targetFrameCount ?? undefined,
          targetFrameIndices: pending.requestedFrameIndices ?? undefined,
        },
      )
      return
    }

    if (
      pending.forceSingleWorker &&
      !pending.isVideoFallback &&
      this.shouldRetryWithSingleWorker(error)
    ) {
      logger.warn(`Single-worker decode failed for ${mediaId}; switching to video element fallback`)

      const skipIndices = Array.from(
        new Set([...pending.skipIndices, ...currentFrames.map((frame) => frame.index)]),
      )

      this.finalizeExtractionMetrics(pending.metrics, 'failed', currentFrames.length)
      this.cleanupExtraction(mediaId)
      this.startVideoElementFallback(
        mediaId,
        pending.blobUrl,
        pending.duration,
        skipIndices,
        currentFrames,
        pending.onProgress,
        pending.priorityRange ?? undefined,
        {
          priorityOnly: pending.priorityOnly,
          targetFrameCount: pending.targetFrameCount ?? undefined,
          targetFrameIndices: pending.requestedFrameIndices ?? undefined,
        },
      )
      return
    }

    if (!pending.isVideoFallback && !pending.fallbackAttempted) {
      logger.warn(`Worker extraction failed for ${mediaId}; switching to video fallback`)

      const skipIndices = Array.from(
        new Set([...pending.skipIndices, ...currentFrames.map((frame) => frame.index)]),
      )

      this.finalizeExtractionMetrics(pending.metrics, 'failed', currentFrames.length)
      this.cleanupExtraction(mediaId)
      this.startVideoElementFallback(
        mediaId,
        pending.blobUrl,
        pending.duration,
        skipIndices,
        currentFrames,
        pending.onProgress,
        pending.priorityRange ?? undefined,
        {
          priorityOnly: pending.priorityOnly,
          targetFrameCount: pending.targetFrameCount ?? undefined,
          targetFrameIndices: pending.requestedFrameIndices ?? undefined,
        },
      )
      return
    }

    this.notifyUpdate(mediaId, {
      frames: currentFrames,
      isComplete: false,
      isExtracting: false,
      progress: 0,
    })
    this.finalizeExtractionMetrics(pending.metrics, 'failed', currentFrames.length)
    this.cleanupExtraction(mediaId)
  }

  private cleanupExtraction(mediaId: string, _options?: { reuseCompletedWorkers?: boolean }): void {
    const pending = this.pendingExtractions.get(mediaId)
    const wasActive = this.activeExtractions.delete(mediaId)
    const queueIndex = this.extractionQueue.indexOf(mediaId)
    if (queueIndex !== -1) {
      this.extractionQueue.splice(queueIndex, 1)
    }

    if (pending) {
      this.pendingExtractions.delete(mediaId)
    }

    if (!this.hasSubscribers(mediaId)) {
      this.scheduleIdleEviction(mediaId)
    }
    this.enforceMemoryBudget()

    if (wasActive) {
      this.startNextQueuedExtraction()
    }
  }

  /**
   * Abort extraction
   */
  abort(mediaId: string): void {
    const pending = this.pendingExtractions.get(mediaId)
    if (pending) {
      const frames = Array.from(pending.extractedFrames.values()).sort((a, b) => a.index - b.index)
      const targetSet = new Set(pending.targetIndices)
      const extractedTargetCount = frames.reduce(
        (count, frame) => (targetSet.has(frame.index) ? count + 1 : count),
        0,
      )
      const progress =
        pending.progressFrames > 0
          ? Math.min(99, Math.round((extractedTargetCount / pending.progressFrames) * 100))
          : 0
      this.notifyUpdate(mediaId, {
        frames,
        isComplete: false,
        isExtracting: false,
        progress,
      })
      this.finalizeExtractionMetrics(pending.metrics, 'aborted', pending.extractedFrames.size)
      this.cleanupExtraction(mediaId)
    }
  }

  /**
   * Get synchronously from cache (for avoiding flash on remount)
   */
  getFromCacheSync(mediaId: string): Filmstrip | null {
    const cached = this.cache.get(mediaId) || null
    if (cached) {
      this.clearIdleEvictionTimer(mediaId)
      this.touchCacheEntry(mediaId)
    }
    return cached
  }

  private diskHydrationPromises = new Map<string, Promise<Filmstrip | null>>()

  /**
   * Hydrate from persisted storage without starting extraction.
   *
   * Filmstrip display does not need the source video blob URL — JPEGs on disk
   * are enough. This lets a clip show its cached frames before useMediaBlobUrl
   * resolves the source, which otherwise serializes (visibility → blobUrl →
   * filmstrip) and adds 50-200ms+ to re-display.
   *
   * Tracked in its own dedupe map (not loadingPromises) so that a later
   * getFilmstrip() call still starts extraction when needed instead of just
   * returning this hydration result.
   */
  async loadFromDisk(mediaId: string, duration: number): Promise<Filmstrip | null> {
    if (duration <= 0) return null

    const cached = this.cache.get(mediaId)
    if (cached?.isComplete) {
      this.touchCacheEntry(mediaId)
      return cached
    }

    const inflight = this.diskHydrationPromises.get(mediaId)
    if (inflight) {
      return inflight
    }

    const tokenAtStart = this.currentGenerationToken(mediaId)
    const promise = (async (): Promise<Filmstrip | null> => {
      const stored = await filmstripStorage.load(mediaId)
      // If clearMedia/clearAll ran while we were reading from OPFS, abandon —
      // re-inserting these frames would resurrect just-cleared cache state.
      if (this.currentGenerationToken(mediaId) !== tokenAtStart) {
        return this.cache.get(mediaId) ?? null
      }
      if (!stored) {
        return this.cache.get(mediaId) ?? null
      }

      const totalFrames = Math.ceil(duration * FRAME_RATE)
      const targetIndices = this.buildTargetIndices(totalFrames, null)
      const targetSet = new Set(targetIndices)
      const existingTargetCount = stored.frames.reduce(
        (count, frame) => (targetSet.has(frame.index) ? count + 1 : count),
        0,
      )

      const filmstrip: Filmstrip = {
        frames: stored.frames,
        isComplete: stored.metadata.isComplete,
        isExtracting: false,
        progress: stored.metadata.isComplete
          ? 100
          : targetIndices.length > 0
            ? Math.round((existingTargetCount / targetIndices.length) * 100)
            : 0,
      }
      this.notifyUpdate(mediaId, filmstrip)
      return filmstrip
    })()

    this.diskHydrationPromises.set(mediaId, promise)
    try {
      return await promise
    } finally {
      this.diskHydrationPromises.delete(mediaId)
    }
  }

  /**
   * Refresh cached frame URLs from persisted storage when a visible tile reports a stale source.
   */
  async refreshFrames(mediaId: string, frameIndices: number[]): Promise<void> {
    const normalizedIndices = Array.from(
      new Set(frameIndices.filter((index) => Number.isInteger(index) && index >= 0)),
    ).sort((a, b) => a - b)
    if (normalizedIndices.length === 0) {
      return
    }

    const refreshedEntries = await Promise.all(
      normalizedIndices.map(async (index) => {
        const frame = await filmstripStorage.loadSingleFrame(mediaId, index)
        return frame ? ([index, frame] as const) : null
      }),
    )
    const refreshedByIndex = new Map(
      refreshedEntries.filter(
        (entry): entry is readonly [number, FilmstripFrame] => entry !== null,
      ),
    )
    if (refreshedByIndex.size === 0) {
      return
    }

    const pending = this.pendingExtractions.get(mediaId)
    if (pending) {
      for (const frame of refreshedByIndex.values()) {
        pending.extractedFrames.set(frame.index, frame)
      }
    }

    const cached = this.cache.get(mediaId)
    if (!cached) {
      if (!pending) {
        return
      }

      const frames = Array.from(pending.extractedFrames.values()).sort((a, b) => a.index - b.index)
      const targetSet = new Set(pending.targetIndices)
      const extractedTargetCount = frames.reduce(
        (count, frame) => (targetSet.has(frame.index) ? count + 1 : count),
        0,
      )
      const progress =
        pending.progressFrames > 0
          ? Math.min(99, Math.round((extractedTargetCount / pending.progressFrames) * 100))
          : 0

      this.notifyUpdate(mediaId, {
        frames,
        isComplete: false,
        isExtracting: true,
        progress,
      })
      return
    }

    let changed = false
    const nextFrames = cached.frames.map((frame) => {
      const refreshed = refreshedByIndex.get(frame.index)
      if (!refreshed) {
        return frame
      }
      if (refreshed.url !== frame.url || refreshed.bitmap !== frame.bitmap) {
        changed = true
      }
      return refreshed
    })

    if (!changed) {
      return
    }

    this.notifyUpdate(mediaId, {
      ...cached,
      frames: nextFrames,
    })
  }

  /**
   * Clear filmstrip for a media item
   */
  async clearMedia(mediaId: string): Promise<void> {
    this.bumpMediaGeneration(mediaId)
    this.unavailableIndicesByMedia.delete(mediaId)
    this.abort(mediaId)
    this.clearIdleEvictionTimer(mediaId)
    this.closeBitmapFrames(this.cache.get(mediaId)?.frames ?? [])
    this.cache.delete(mediaId)
    this.clearCacheMeta(mediaId)
    filmstripStorage.revokeUrls(mediaId)
    const callbacks = this.updateCallbacks.get(mediaId)
    if (callbacks) {
      const emptyFilmstrip: Filmstrip = {
        frames: [],
        isComplete: false,
        isExtracting: false,
        progress: 0,
      }
      for (const callback of callbacks) {
        callback(emptyFilmstrip)
      }
    }
    await filmstripStorage.delete(mediaId)
  }

  /**
   * Clear all
   */
  async clearAll(): Promise<void> {
    this.globalGeneration += 1
    this.mediaGeneration.clear()
    this.unavailableIndicesByMedia.clear()
    for (const mediaId of Array.from(this.pendingExtractions.keys())) {
      this.abort(mediaId)
    }
    for (const mediaId of this.cache.keys()) {
      this.clearIdleEvictionTimer(mediaId)
    }
    for (const filmstrip of this.cache.values()) {
      this.closeBitmapFrames(filmstrip.frames)
    }
    this.cache.clear()
    this.memoryState.clear()
    await filmstripStorage.clearAll()
  }

  /**
   * Dispose
   *
   * IMPORTANT:
   * - This is runtime cleanup only (workers, timers, in-memory URLs/cache).
   * - Do NOT clear persisted filmstrip files here.
   *   Persistent filmstrip data must survive page refresh so F5 can reuse cache.
   * - Use clearAll()/clearMedia() only for explicit user/debug cache reset flows.
   */
  async dispose(): Promise<void> {
    this.globalGeneration += 1
    this.mediaGeneration.clear()
    this.unavailableIndicesByMedia.clear()
    this.activeConsumerCounts.clear()
    for (const mediaId of Array.from(this.pendingExtractions.keys())) {
      this.abort(mediaId)
    }
    // Revoke in-memory object URLs only; keep persisted filmstrip files.
    for (const mediaId of this.cache.keys()) {
      this.clearIdleEvictionTimer(mediaId)
      filmstripStorage.revokeUrls(mediaId)
    }
    for (const filmstrip of this.cache.values()) {
      this.closeBitmapFrames(filmstrip.frames)
    }
    this.cache.clear()
    this.memoryState.clear()
    this.pendingExtractions.clear()
    this.diskHydrationPromises.clear()
    this.clearMetrics()
    this.updateCallbacks.clear()
    this.loadingPromises.clear()
    this.activeExtractions.clear()
    this.extractionQueue = []
  }
}

// Singleton
export const filmstripCache = new FilmstripCacheService()

declare global {
  interface Window {
    __filmstripCache?: FilmstripCacheService
    __filmstripMetrics?: {
      getSnapshot: () => FilmstripMetricsSnapshot
      clear: () => void
    }
  }
}

if (import.meta.env.DEV && typeof window !== 'undefined') {
  window.__filmstripCache = filmstripCache
  window.__filmstripMetrics = {
    getSnapshot: () => filmstripCache.getMetricsSnapshot(),
    clear: () => filmstripCache.clearMetrics(),
  }
}
