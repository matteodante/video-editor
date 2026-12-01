/**
 * Waveform Cache Service
 *
 * Manages waveform data caching with:
 * - In-memory LRU cache for fast access
 * - IndexedDB binned persistence for progressive decode durability
 * - OPFS multi-resolution persistence for zoom/range reads
 * - Off-main-thread native Rust waveform extraction (`HostBridge.media.extractWaveform`), with WebAudio fallback for non-disk blobs
 * - Auto-migration from legacy IndexedDB storage
 */

import { createLogger } from '@/shared/logging/logger'
import { getSideWork } from '@/_legacy/side-work'
import {
  waveformOPFSStorage,
  WAVEFORM_LEVELS,
  chooseLevelForZoom,
  type MultiResolutionWaveform,
} from './waveform-opfs-storage'
import { SizedAccessedMemoryCache } from './sized-accessed-memory-cache'
import type { WaveformBin } from '@/types/storage'
import {
  getWaveform as getLegacyWaveformFromIndexedDB,
  getWaveformRecord as getWaveformRecordFromIndexedDB,
  getWaveformMeta as getWaveformMetaFromIndexedDB,
  getWaveformBins as getWaveformBinsFromIndexedDB,
  saveWaveformBin as saveWaveformBinToIndexedDB,
  saveWaveformMeta as saveWaveformMetaToIndexedDB,
  deleteWaveform as deleteWaveformFromIndexedDB,
} from '@/_legacy/infrastructure/storage'

const logger = createLogger('WaveformCache')

// Memory cache budget — the working-set ceiling for resident waveforms.
// Full-resolution peaks are ~14.4MB/hour (500 samples/sec, stereo), so the old
// 20MB held only a small working set and a single long clip could evict
// everything else. 128MB keeps several hours of waveform resident so the clips around the
// viewport stay cached and remounts (e.g. dragging a clip to another track) hit
// the sync cache instead of reloading with a skeleton flash.
// Note: SizedAccessedMemoryCache retains entries larger than this budget rather
// than dropping them, so a single clip longer than ~4.5h is still cached (it
// just evicts the rest of the working set while resident).
const MAX_CACHE_SIZE_BYTES = 128 * 1024 * 1024 // 128MB
// Separate, smaller budget for downsampled display levels (see getDisplayLevel).
// These are what the timeline renders: a zoom-appropriate resolution level
// (e.g. 10–50 samples/sec when zoomed out) is a fraction of the full-res peaks,
// so the working set of visible clips stays tiny regardless of clip length.
const MAX_LEVEL_CACHE_SIZE_BYTES = 64 * 1024 * 1024 // 64MB
/** Waveform decodes at once: the width of the side-work scheduler's cpu lane (was 1). */
const maxConcurrentWaveformGenerations = () => getSideWork().width('cpu')

// Samples per second for waveform generation (highest resolution)
const SAMPLES_PER_SECOND: number = WAVEFORM_LEVELS[0] // 500 samples/sec
const WAVEFORM_OVERVIEW_SAMPLES_PER_SECOND: number = WAVEFORM_LEVELS[WAVEFORM_LEVELS.length - 1]! // 10 samples/sec
const WAVEFORM_VISIBLE_RANGE_MAX_SAMPLES_PER_SECOND = 100
const WAVEFORM_BIN_DURATION_SEC = 30
const WAVEFORM_BIN_SAMPLES = SAMPLES_PER_SECOND * WAVEFORM_BIN_DURATION_SEC

export interface CachedWaveform {
  peaks: Float32Array
  duration: number
  sampleRate: number
  channels: number
  stereo: boolean
  maxPeak: number
  loadedSamples: number
  sizeBytes: number
  lastAccessed: number
  isComplete: boolean
}

/**
 * A single downsampled resolution level used for timeline rendering. Unlike
 * CachedWaveform this never holds full-resolution peaks unless the chosen zoom
 * level is the highest one — when zoomed out it is a small fraction of the size.
 */
export interface CachedWaveformLevel {
  peaks: Float32Array
  sampleRate: number
  channels: number
  stereo: boolean
  duration: number
  maxPeak: number
  loadedSamples: number
  sizeBytes: number
  lastAccessed: number
}

class AbortError extends Error {
  constructor(message = 'Aborted') {
    super(message)
    this.name = 'AbortError'
  }
}

interface PendingRequest {
  promise: Promise<CachedWaveform>
  requestId: string
  status: 'queued' | 'running'
  reject: (error: Error) => void
}

interface QueuedGeneration {
  mediaId: string
  queueKey: string
  requestId: string
  controller: AbortController
  run: (signal: AbortSignal) => Promise<CachedWaveform>
  resolve: (waveform: CachedWaveform) => void
  reject: (error: Error) => void
}

type WaveformUpdateCallback = (waveform: CachedWaveform) => void

interface WaveformGenerationOptions {
  samplesPerSecond?: number
  persistBins?: boolean
  persistOPFS?: boolean
  timeoutMs?: number
  startTimeSec?: number
  endTimeSec?: number
  updateMemoryCache?: boolean
  isComplete?: boolean
  signal?: AbortSignal
}

class WaveformCacheService {
  private memoryCache = new SizedAccessedMemoryCache<CachedWaveform>(MAX_CACHE_SIZE_BYTES)
  private levelCache = new SizedAccessedMemoryCache<CachedWaveformLevel>(MAX_LEVEL_CACHE_SIZE_BYTES)
  private rangeCache = new SizedAccessedMemoryCache<CachedWaveform>(MAX_LEVEL_CACHE_SIZE_BYTES)
  private pendingLevelRequests = new Map<string, Promise<CachedWaveformLevel | null>>()
  private pendingRangeRequests = new Map<string, Promise<CachedWaveform | null>>()
  // Generation tokens guard against clearMedia/clearAll racing with in-flight
  // OPFS reads or native/JS waveform decodes: async operations capture the
  // token at the start and drop their writes/cache inserts if it moved on.
  private mediaGeneration = new Map<string, number>()
  private globalGeneration = 0
  private activeConsumerCounts = new Map<string, number>()
  private storageMissMediaIds = new Set<string>()
  private inFlightPrefetches = new Set<string>()
  private pendingRequests = new Map<string, PendingRequest>()
  private pendingQueueRequests = new Map<string, PendingRequest>()
  private updateCallbacks = new Map<string, Set<WaveformUpdateCallback>>()
  private clearCallbacks = new Map<string, Set<() => void>>()
  private workerRequestId = 0
  private generationQueue: QueuedGeneration[] = []
  private activeGenerations = new Set<string>()
  private workerRejectors = new Map<string, (error: Error) => void>()
  private fallbackAbortControllers = new Map<string, AbortController>()
  private mediaPathResolver: ((mediaId: string) => string | undefined) | null = null

  setMediaPathResolver(resolver: (mediaId: string) => string | undefined): void {
    this.mediaPathResolver = resolver
  }

  private currentGenerationToken(mediaId: string): string {
    return `${this.globalGeneration}:${this.mediaGeneration.get(mediaId) ?? 0}`
  }

  private bumpMediaGeneration(mediaId: string): void {
    this.mediaGeneration.set(mediaId, (this.mediaGeneration.get(mediaId) ?? 0) + 1)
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

  private enqueueTask(
    mediaId: string,
    queueKey: string,
    run: (requestId: string, signal: AbortSignal) => Promise<CachedWaveform>,
    options: { trackAsFullPending?: boolean } = {},
  ): Promise<CachedWaveform> {
    const requestId = `waveform-${++this.workerRequestId}`
    const controller = new AbortController()
    const trackAsFullPending = options.trackAsFullPending ?? false

    let resolvePromise!: (waveform: CachedWaveform) => void
    let rejectPromise!: (error: Error) => void
    const promise = new Promise<CachedWaveform>((resolve, reject) => {
      resolvePromise = resolve
      rejectPromise = reject
    })

    const pendingEntry: PendingRequest = {
      promise,
      requestId,
      status: 'queued',
      reject: rejectPromise,
    }

    this.fallbackAbortControllers.set(requestId, controller)
    this.workerRejectors.set(requestId, (err) => {
      controller.abort()
      rejectPromise(err)
    })

    if (trackAsFullPending) {
      this.pendingRequests.set(mediaId, pendingEntry)
    }
    this.pendingQueueRequests.set(queueKey, pendingEntry)

    this.generationQueue.push({
      mediaId,
      queueKey,
      requestId,
      controller,
      run: (signal) => run(requestId, signal),
      resolve: resolvePromise,
      reject: rejectPromise,
    })

    this.processGenerationQueue()
    return promise
  }

  private enqueueGeneration(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
  ): Promise<CachedWaveform> {
    return this.enqueueTask(
      mediaId,
      mediaId,
      (requestId, signal) => this.generateWaveform(mediaId, blobUrl, requestId, onProgress, signal),
      { trackAsFullPending: true },
    )
  }

  private processGenerationQueue(): void {
    while (
      this.activeGenerations.size < maxConcurrentWaveformGenerations() &&
      this.generationQueue.length > 0
    ) {
      const queued = this.generationQueue.shift()
      if (!queued) return

      const pending = this.pendingQueueRequests.get(queued.queueKey)
      if (!pending || pending.requestId !== queued.requestId) {
        queued.reject(new Error('Superseded'))
        continue
      }

      pending.status = 'running'
      this.activeGenerations.add(queued.queueKey)
      void this.startQueuedGeneration(queued)
    }
  }

  private async startQueuedGeneration(queued: QueuedGeneration): Promise<void> {
    try {
      const waveform = await queued.run(queued.controller.signal)
      queued.resolve(waveform)
    } catch (error) {
      queued.reject(error instanceof Error ? error : new Error(String(error)))
    } finally {
      // Guard deletes with requestId so a stale finally from an aborted
      // run doesn't stomp a newer generation's tracking entries.
      const pending = this.pendingQueueRequests.get(queued.queueKey)
      const isStale = pending && pending.requestId !== queued.requestId
      if (!isStale) {
        this.activeGenerations.delete(queued.queueKey)
        this.pendingQueueRequests.delete(queued.queueKey)
        const fullPending = this.pendingRequests.get(queued.mediaId)
        if (fullPending && fullPending.requestId === queued.requestId) {
          this.pendingRequests.delete(queued.mediaId)
        }
      }
      this.fallbackAbortControllers.delete(queued.requestId)
      this.workerRejectors.delete(queued.requestId)
      this.processGenerationQueue()
    }
  }

  /**
   * Subscribe to waveform updates for progressive loading
   */
  subscribe(mediaId: string, callback: WaveformUpdateCallback): () => void {
    if (!this.updateCallbacks.has(mediaId)) {
      this.updateCallbacks.set(mediaId, new Set())
    }
    this.updateCallbacks.get(mediaId)!.add(callback)
    return () => {
      const callbacks = this.updateCallbacks.get(mediaId)
      if (callbacks) {
        callbacks.delete(callback)
        if (callbacks.size === 0) {
          this.updateCallbacks.delete(mediaId)
        }
      }
    }
  }

  subscribeClear(mediaId: string, callback: () => void): () => void {
    if (!this.clearCallbacks.has(mediaId)) {
      this.clearCallbacks.set(mediaId, new Set())
    }
    this.clearCallbacks.get(mediaId)!.add(callback)
    return () => {
      const callbacks = this.clearCallbacks.get(mediaId)
      if (callbacks) {
        callbacks.delete(callback)
        if (callbacks.size === 0) {
          this.clearCallbacks.delete(mediaId)
        }
      }
    }
  }

  /**
   * Notify subscribers of waveform updates
   */
  private notifyUpdate(mediaId: string, waveform: CachedWaveform): void {
    const callbacks = this.updateCallbacks.get(mediaId)
    if (callbacks) {
      for (const callback of callbacks) {
        callback(waveform)
      }
    }
  }

  /**
   * Get waveform from memory cache (private)
   */
  private getFromMemoryCache(mediaId: string): CachedWaveform | null {
    return this.memoryCache.get(mediaId)
  }

  /**
   * Check if waveform exists in memory cache (synchronous)
   * Used to avoid skeleton flash when component remounts
   */
  getFromMemoryCacheSync(mediaId: string): CachedWaveform | null {
    return this.getFromMemoryCache(mediaId)
  }

  hasPendingGeneration(mediaId: string): boolean {
    return this.pendingRequests.has(mediaId)
  }

  /**
   * Add waveform to memory cache with LRU eviction
   */
  private addToMemoryCache(mediaId: string, data: CachedWaveform): void {
    this.memoryCache.add(mediaId, data)
  }

  private levelCacheKey(mediaId: string, levelIndex: number): string {
    return `${mediaId}:${levelIndex}`
  }

  private currentLevelToken(mediaId: string): string {
    return this.currentGenerationToken(mediaId)
  }

  /**
   * Synchronously read a cached display level. Lets a remounting clip render
   * immediately (no skeleton) when the level was already loaded this session.
   */
  getDisplayLevelSync(mediaId: string, levelIndex: number): CachedWaveformLevel | null {
    return this.levelCache.get(this.levelCacheKey(mediaId, levelIndex))
  }

  /**
   * Load a single downsampled resolution level for display, from the persisted
   * OPFS multi-resolution file. Returns null when no persisted waveform exists
   * (caller should fall back to the full-resolution generate/load path).
   *
   * This is what the timeline should render from: it keeps only a
   * zoom-appropriate level resident (tiny when zoomed out) instead of the full
   * 500-samples/sec peaks, so display memory is bounded regardless of clip
   * length. Max-pooling during downsampling preserves the global peak, so
   * normalization is consistent across levels.
   */
  async getDisplayLevel(mediaId: string, levelIndex: number): Promise<CachedWaveformLevel | null> {
    const key = this.levelCacheKey(mediaId, levelIndex)
    const cached = this.levelCache.get(key)
    if (cached) return cached

    // De-dupe concurrent loads of the same level (e.g. several clips of the
    // same media entering the viewport at once).
    const inFlight = this.pendingLevelRequests.get(key)
    if (inFlight) return inFlight

    const tokenAtStart = this.currentLevelToken(mediaId)
    const request = (async (): Promise<CachedWaveformLevel | null> => {
      const level = await waveformOPFSStorage.getLevel(mediaId, levelIndex)
      if (!level) return null

      // If clearMedia/clearAll ran while we were reading OPFS, drop the result —
      // re-inserting it would resurrect a just-cleared level.
      if (this.currentLevelToken(mediaId) !== tokenAtStart) return null

      const floatsPerSample = level.channels >= 2 ? 2 : 1
      const sampleCount = level.peaks.length / floatsPerSample
      const result: CachedWaveformLevel = {
        peaks: level.peaks,
        sampleRate: level.sampleRate,
        channels: level.channels,
        stereo: level.channels >= 2,
        duration: level.sampleRate > 0 ? sampleCount / level.sampleRate : 0,
        maxPeak: this.computeMaxPeak(level.peaks),
        loadedSamples: level.peaks.length,
        sizeBytes: level.peaks.byteLength,
        lastAccessed: Date.now(),
      }
      this.levelCache.add(key, result)
      return result
    })().finally(() => {
      this.pendingLevelRequests.delete(key)
    })

    this.pendingLevelRequests.set(key, request)
    return request
  }

  private makeCachedWaveform(
    peaks: Float32Array,
    duration: number,
    channels: number,
    isComplete: boolean,
    stereo = false,
    maxPeak = 1,
    loadedSamples = peaks.length,
    sampleRate = SAMPLES_PER_SECOND,
  ): CachedWaveform {
    return {
      peaks,
      duration,
      sampleRate,
      channels,
      stereo,
      maxPeak: maxPeak > 0 ? maxPeak : 1,
      loadedSamples: Math.max(0, Math.min(peaks.length, loadedSamples)),
      sizeBytes: peaks.byteLength,
      lastAccessed: Date.now(),
      isComplete,
    }
  }

  private computeMaxPeak(peaks: Float32Array): number {
    let maxPeak = 0
    for (let i = 0; i < peaks.length; i++) {
      const value = peaks[i] ?? 0
      if (value > maxPeak) {
        maxPeak = value
      }
    }
    return maxPeak > 0 ? maxPeak : 1
  }

  private async persistToOPFS(
    mediaId: string,
    peaks: Float32Array,
    duration: number,
    channels: number,
    sourceSampleRate = SAMPLES_PER_SECOND,
    tokenAtStart?: string,
  ): Promise<void> {
    try {
      if (tokenAtStart !== undefined && this.currentGenerationToken(mediaId) !== tokenAtStart) {
        return
      }
      const levels = waveformOPFSStorage.generateMultiResolution(
        peaks,
        sourceSampleRate,
        duration,
        channels >= 2 ? 2 : 1,
      )

      const multiRes: MultiResolutionWaveform = {
        duration,
        channels,
        levels,
      }

      if (tokenAtStart !== undefined && this.currentGenerationToken(mediaId) !== tokenAtStart) {
        return
      }
      await waveformOPFSStorage.save(mediaId, multiRes)
    } catch (saveError) {
      logger.warn('Failed to persist waveform to OPFS:', saveError)
    }
  }

  private async persistBinnedWaveform(
    mediaId: string,
    peaks: Float32Array,
    duration: number,
    channels: number,
    tokenAtStart?: string,
  ): Promise<void> {
    if (tokenAtStart !== undefined && this.currentGenerationToken(mediaId) !== tokenAtStart) {
      return
    }
    await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
      logger.debug('Failed to clear waveform before persist:', mediaId, e)
    })

    const binCount = Math.ceil(peaks.length / WAVEFORM_BIN_SAMPLES)
    const now = Date.now()
    for (let binIndex = 0; binIndex < binCount; binIndex++) {
      if (tokenAtStart !== undefined && this.currentGenerationToken(mediaId) !== tokenAtStart) {
        return
      }
      const start = binIndex * WAVEFORM_BIN_SAMPLES
      const end = Math.min(start + WAVEFORM_BIN_SAMPLES, peaks.length)
      const chunk = peaks.slice(start, end)
      const bin: WaveformBin = {
        id: `${mediaId}:bin:${binIndex}`,
        mediaId,
        kind: 'bin',
        binIndex,
        peaks: chunk.buffer,
        samples: chunk.length,
        createdAt: now,
      }
      await saveWaveformBinToIndexedDB(bin)
    }

    if (tokenAtStart !== undefined && this.currentGenerationToken(mediaId) !== tokenAtStart) {
      return
    }
    await saveWaveformMetaToIndexedDB({
      id: mediaId,
      mediaId,
      kind: 'meta',
      sampleRate: SAMPLES_PER_SECOND,
      totalSamples: peaks.length,
      binCount,
      binDurationSec: WAVEFORM_BIN_DURATION_SEC,
      duration,
      channels,
      stereo: channels >= 2 || undefined,
      createdAt: now,
    })
  }

  /**
   * Load waveform from storage:
   * 1) IndexedDB streamed bins (meta + bins)
   * 2) OPFS multi-resolution cache
   * 3) Legacy IndexedDB single-record waveform
   */
  private async loadFromStorage(mediaId: string): Promise<CachedWaveform | null> {
    const tokenAtStart = this.currentGenerationToken(mediaId)
    const isTokenCurrent = () => this.currentGenerationToken(mediaId) === tokenAtStart

    // Try binned IndexedDB first (new progressive format).
    try {
      const meta = await getWaveformMetaFromIndexedDB(mediaId)
      if (!isTokenCurrent()) return null
      if (meta) {
        if (meta.sampleRate !== SAMPLES_PER_SECOND) {
          logger.debug(
            `Stale waveform sample rate for ${mediaId}; clearing ${meta.sampleRate}Hz cache`,
          )
          await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
            logger.debug('Failed to clear stale-rate waveform:', mediaId, e)
          })
          return null
        }

        // Reject old mono data for multi-channel sources — force regeneration as stereo
        if (meta.channels >= 2 && !meta.stereo) {
          logger.debug(
            `Stale mono waveform for stereo source ${mediaId}; clearing and regenerating`,
          )
          await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
            logger.debug('Failed to clear stale mono waveform:', mediaId, e)
          })
          return null
        }

        const bins = await getWaveformBinsFromIndexedDB(mediaId, meta.binCount)
        if (!isTokenCurrent()) return null
        if (bins.length === meta.binCount) {
          const peaks = new Float32Array(meta.totalSamples)
          let writeOffset = 0
          let valid = true

          for (let i = 0; i < bins.length; i++) {
            const bin = bins[i]
            if (!bin || bin.binIndex !== i || !bin.peaks) {
              valid = false
              break
            }

            const binPeaks = new Float32Array(bin.peaks)
            const expectedSamples = Math.max(0, bin.samples ?? binPeaks.length)
            const available = Math.min(expectedSamples, binPeaks.length, peaks.length - writeOffset)
            if (available <= 0) {
              valid = false
              break
            }

            peaks.set(binPeaks.subarray(0, available), writeOffset)
            writeOffset += available
          }

          if (valid && writeOffset === meta.totalSamples) {
            const cached: CachedWaveform = {
              peaks,
              duration: meta.duration,
              sampleRate: meta.sampleRate,
              channels: meta.channels,
              stereo: meta.stereo === true,
              maxPeak: this.computeMaxPeak(peaks),
              loadedSamples: peaks.length,
              sizeBytes: peaks.byteLength,
              lastAccessed: Date.now(),
              isComplete: true,
            }

            this.storageMissMediaIds.delete(mediaId)
            this.addToMemoryCache(mediaId, cached)
            this.notifyUpdate(mediaId, cached)
            return cached
          }
        }

        logger.warn(`Invalid waveform bins for ${mediaId}; clearing and regenerating`)
        await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
          logger.debug('Failed to clear invalid waveform bins:', mediaId, e)
        })
        return null
      }

      // If bins exist but meta completion marker is missing, treat as interrupted decode.
      // Do not fall back to potentially stale legacy/OPFS data for this media.
      const firstBin = await getWaveformRecordFromIndexedDB(`${mediaId}:bin:0`)
      if (!isTokenCurrent()) return null
      if (firstBin && 'kind' in firstBin && firstBin.kind === 'bin') {
        logger.warn(`Partial waveform bins detected without meta for ${mediaId}; regenerating`)
        await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
          logger.debug('Failed to clear partial waveform:', mediaId, e)
        })
        return null
      }
    } catch (error) {
      logger.warn(`Failed to load binned waveform from IndexedDB: ${mediaId}`, error)
    }

    // Fallback: try OPFS.
    try {
      const level = await waveformOPFSStorage.getLevel(mediaId, 0)
      if (!isTokenCurrent()) return null
      if (level) {
        // Level 0 may be an import-time overview waveform. It is useful for
        // display-level reads, but getWaveform() means "full detail".
        if (level.sampleRate !== SAMPLES_PER_SECOND) {
          return null
        }
        const floatsPerSample = level.channels >= 2 ? 2 : 1
        const cached: CachedWaveform = {
          peaks: level.peaks,
          duration: level.peaks.length / floatsPerSample / level.sampleRate,
          sampleRate: level.sampleRate,
          channels: level.channels,
          stereo: level.channels >= 2,
          maxPeak: this.computeMaxPeak(level.peaks),
          loadedSamples: level.peaks.length,
          sizeBytes: level.peaks.byteLength,
          lastAccessed: Date.now(),
          isComplete: true,
        }

        this.storageMissMediaIds.delete(mediaId)
        this.addToMemoryCache(mediaId, cached)
        this.notifyUpdate(mediaId, cached)
        return cached
      }
    } catch (err) {
      logger.warn('Failed to load waveform from OPFS, deleting corrupted data:', err)
      await waveformOPFSStorage.delete(mediaId).catch((e) => {
        logger.debug('Failed to delete corrupted OPFS waveform:', mediaId, e)
      })
    }

    // Fallback: Try legacy IndexedDB and migrate.
    try {
      const stored = await getLegacyWaveformFromIndexedDB(mediaId)
      if (!isTokenCurrent()) return null

      if (stored && stored.peaks) {
        if (stored.sampleRate !== SAMPLES_PER_SECOND) {
          logger.debug(
            `Stale legacy waveform sample rate for ${mediaId}; clearing ${stored.sampleRate}Hz cache`,
          )
          await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
            logger.debug('Failed to clear stale legacy waveform:', mediaId, e)
          })
          return null
        }

        const peaks = new Float32Array(stored.peaks)

        const cached: CachedWaveform = {
          peaks,
          duration: stored.duration,
          sampleRate: stored.sampleRate,
          channels: stored.channels,
          stereo: false,
          maxPeak: this.computeMaxPeak(peaks),
          loadedSamples: peaks.length,
          sizeBytes: stored.peaks.byteLength,
          lastAccessed: Date.now(),
          isComplete: true,
        }

        this.storageMissMediaIds.delete(mediaId)
        this.addToMemoryCache(mediaId, cached)
        this.notifyUpdate(mediaId, cached)
        this.migrateToOPFS(mediaId, peaks, stored.duration, stored.channels).catch((e) => {
          logger.debug('Waveform OPFS migration failed:', mediaId, e)
        })

        return cached
      }
    } catch (error) {
      logger.warn(`Failed to load legacy waveform from IndexedDB: ${mediaId}`, error)
    }

    return null
  }

  /**
   * Migrate waveform from IndexedDB to OPFS with multi-resolution
   */
  private async migrateToOPFS(
    mediaId: string,
    peaks: Float32Array,
    duration: number,
    channels: number,
  ): Promise<void> {
    try {
      // Generate multi-resolution levels from source peaks
      const levels = waveformOPFSStorage.generateMultiResolution(
        peaks,
        100, // Legacy IndexedDB stored at 100 samples/sec
        duration,
      )

      const multiRes: MultiResolutionWaveform = {
        duration,
        channels,
        levels,
      }

      await waveformOPFSStorage.save(mediaId, multiRes)

      // Delete from IndexedDB after successful migration
      await deleteWaveformFromIndexedDB(mediaId)
      logger.debug(`Migrated waveform ${mediaId} from IndexedDB to OPFS`)
    } catch (err) {
      logger.warn(`Failed to migrate waveform ${mediaId}:`, err)
    }
  }

  /**
   * Generate waveform via native Rust `extractWaveform` IPC.
   */
  private async generateNativeWaveform(
    mediaId: string,
    onProgress?: (progress: number) => void,
    options: WaveformGenerationOptions = {},
  ): Promise<CachedWaveform | null> {
    const extractWaveform =
      typeof window !== 'undefined' ? window.editorHost?.media?.extractWaveform : undefined
    const diskPath = this.mediaPathResolver?.(mediaId)
    if (!extractWaveform || !diskPath) {
      return null
    }
    const signal = options.signal
    if (signal?.aborted) {
      throw new AbortError()
    }
    const tokenAtStart = this.currentGenerationToken(mediaId)
    const samplesPerSecond = options.samplesPerSecond ?? SAMPLES_PER_SECOND
    const persistBins = options.persistBins ?? samplesPerSecond === SAMPLES_PER_SECOND
    const persistOPFS = options.persistOPFS ?? true
    const updateMemoryCache = options.updateMemoryCache ?? true
    const isCompleteResult = options.isComplete ?? true

    onProgress?.(20)

    const raw = await (async () => {
      if (!signal) {
        return await extractWaveform(diskPath, samplesPerSecond)
      }
      let onAbort: (() => void) | undefined
      const abortPromise = new Promise<never>((_, reject) => {
        if (signal.aborted) {
          reject(new AbortError())
          return
        }
        onAbort = () => reject(new AbortError())
        signal.addEventListener('abort', onAbort, { once: true })
      })
      try {
        return await Promise.race([extractWaveform(diskPath, samplesPerSecond), abortPromise])
      } finally {
        if (onAbort) {
          signal.removeEventListener('abort', onAbort)
        }
      }
    })()

    if (signal?.aborted || this.currentGenerationToken(mediaId) !== tokenAtStart) {
      throw new AbortError()
    }

    const peaks = raw.peaks instanceof Float32Array ? raw.peaks : new Float32Array(raw.peaks)

    let maxPeak = 0
    for (let i = 0; i < peaks.length; i++) {
      const v = peaks[i] ?? 0
      if (v > maxPeak) maxPeak = v
    }
    if (maxPeak <= 0) maxPeak = 1

    const cached = this.makeCachedWaveform(
      peaks,
      raw.duration,
      1,
      isCompleteResult,
      false,
      maxPeak,
      peaks.length,
      raw.samplesPerSecond,
    )
    if (updateMemoryCache) {
      this.storageMissMediaIds.delete(mediaId)
      this.addToMemoryCache(mediaId, cached)
      this.notifyUpdate(mediaId, cached)
    }
    if (persistBins && samplesPerSecond === SAMPLES_PER_SECOND) {
      void this.persistBinnedWaveform(mediaId, peaks, raw.duration, 1, tokenAtStart).catch(
        (saveError) => {
          logger.warn('Failed to persist native waveform bins to IndexedDB:', saveError)
        },
      )
    }
    if (persistOPFS) {
      void this.persistToOPFS(mediaId, peaks, raw.duration, 1, samplesPerSecond, tokenAtStart)
    }
    onProgress?.(100)
    return cached
  }

  /**
   * Generate stereo interleaved peaks from an AudioBuffer (fallback path)
   */
  private generateStereoPeaksFallback(
    audioBuffer: AudioBuffer,
    channels: number,
    numOutputSamples: number,
    samplesPerOutput: number,
    duration: number,
    throwIfAborted: () => void,
    onProgress?: (progress: number) => void,
  ): CachedWaveform {
    const ch0 = audioBuffer.getChannelData(0)
    const ch1 = audioBuffer.getChannelData(Math.min(1, channels - 1))
    const peaks = new Float32Array(numOutputSamples * 2)

    for (let i = 0; i < numOutputSamples; i++) {
      const startIdx = i * samplesPerOutput
      const endIdx = Math.min(startIdx + samplesPerOutput, audioBuffer.length)

      let maxL = 0
      let maxR = 0
      for (let j = startIdx; j < endIdx; j++) {
        const lVal = Math.abs(ch0[j] ?? 0)
        const rVal = Math.abs(ch1[j] ?? 0)
        if (lVal > maxL) maxL = lVal
        if (rVal > maxR) maxR = rVal
      }
      peaks[i * 2] = maxL
      peaks[i * 2 + 1] = maxR
      if ((i & 255) === 0) {
        throwIfAborted()
      }
    }
    onProgress?.(85)
    throwIfAborted()

    // Normalize to 0-1 range
    let maxPeak = 0
    for (let i = 0; i < peaks.length; i++) {
      if (peaks[i]! > maxPeak) maxPeak = peaks[i]!
    }
    if (maxPeak > 0) {
      for (let i = 0; i < peaks.length; i++) {
        peaks[i] = peaks[i]! / maxPeak
      }
    }

    return this.makeCachedWaveform(peaks, duration, channels, true, true)
  }

  /**
   * Generate mono peaks from an AudioBuffer (fallback path)
   */
  private generateMonoPeaksFallback(
    audioBuffer: AudioBuffer,
    channels: number,
    numOutputSamples: number,
    samplesPerOutput: number,
    duration: number,
    throwIfAborted: () => void,
    onProgress?: (progress: number) => void,
  ): CachedWaveform {
    // Mix channels to mono
    const monoSamples = new Float32Array(audioBuffer.length)
    for (let c = 0; c < channels; c++) {
      const channelData = audioBuffer.getChannelData(c)
      for (let i = 0; i < audioBuffer.length; i++) {
        monoSamples[i]! += channelData[i]! / channels
        if ((i & 4095) === 0) {
          throwIfAborted()
        }
      }
    }
    onProgress?.(70)
    throwIfAborted()

    const peaks = new Float32Array(numOutputSamples)

    for (let i = 0; i < numOutputSamples; i++) {
      const startIdx = i * samplesPerOutput
      const endIdx = Math.min(startIdx + samplesPerOutput, audioBuffer.length)

      let maxVal = 0
      for (let j = startIdx; j < endIdx; j++) {
        const val = Math.abs(monoSamples[j] ?? 0)
        if (val > maxVal) maxVal = val
      }
      peaks[i] = maxVal
      if ((i & 255) === 0) {
        throwIfAborted()
      }
    }
    onProgress?.(85)
    throwIfAborted()

    // Normalize to 0-1 range
    let maxPeak = 0
    for (let i = 0; i < peaks.length; i++) {
      if (peaks[i]! > maxPeak) maxPeak = peaks[i]!
    }
    if (maxPeak > 0) {
      for (let i = 0; i < peaks.length; i++) {
        peaks[i] = peaks[i]! / maxPeak
      }
    }

    return this.makeCachedWaveform(peaks, duration, channels, true, false)
  }

  /**
   * Fallback: Generate waveform using AudioContext on main thread
   * Used when worker fails (e.g., mediabunny not available)
   */
  private async generateWaveformFallback(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
    signal?: AbortSignal,
  ): Promise<CachedWaveform> {
    if (signal?.aborted) {
      throw new AbortError()
    }
    const tokenAtStart = this.currentGenerationToken(mediaId)
    onProgress?.(10)

    const throwIfAborted = () => {
      if (signal?.aborted || this.currentGenerationToken(mediaId) !== tokenAtStart) {
        throw new AbortError()
      }
    }

    try {
      // Fetch the audio file
      const response = await fetch(blobUrl, signal ? { signal } : undefined)
      throwIfAborted()

      const arrayBuffer = await response.arrayBuffer()
      onProgress?.(30)
      throwIfAborted()

      // Decode with AudioContext
      const audioContext = new AudioContext()
      const closeContext = () => {
        void audioContext.close().catch((e) => {
          logger.debug('Failed to close AudioContext during abort:', e)
        })
      }
      signal?.addEventListener('abort', closeContext, { once: true })

      try {
        const audioBuffer = await audioContext.decodeAudioData(arrayBuffer)
        onProgress?.(60)
        throwIfAborted()

        const duration = audioBuffer.duration
        const channels = audioBuffer.numberOfChannels
        const stereo = channels >= 2

        // Downsample to target samples per second
        const numOutputSamples = Math.ceil(duration * SAMPLES_PER_SECOND)
        const samplesPerOutput = Math.floor(audioBuffer.length / numOutputSamples)

        const cached = stereo
          ? this.generateStereoPeaksFallback(
              audioBuffer,
              channels,
              numOutputSamples,
              samplesPerOutput,
              duration,
              throwIfAborted,
              onProgress,
            )
          : this.generateMonoPeaksFallback(
              audioBuffer,
              channels,
              numOutputSamples,
              samplesPerOutput,
              duration,
              throwIfAborted,
              onProgress,
            )

        // Add to memory cache
        throwIfAborted()
        this.storageMissMediaIds.delete(mediaId)
        this.addToMemoryCache(mediaId, cached)
        this.notifyUpdate(mediaId, cached)

        await this.persistBinnedWaveform(
          mediaId,
          cached.peaks,
          duration,
          channels,
          tokenAtStart,
        ).catch((saveError) => {
          logger.warn('Failed to persist waveform bins to IndexedDB:', saveError)
        })
        void this.persistToOPFS(
          mediaId,
          cached.peaks,
          duration,
          channels,
          SAMPLES_PER_SECOND,
          tokenAtStart,
        )

        onProgress?.(100)
        return cached
      } finally {
        signal?.removeEventListener('abort', closeContext)
        await audioContext.close().catch((e) => {
          logger.debug('Failed to close AudioContext:', e)
        })
      }
    } catch (error) {
      if (error instanceof AbortError) {
        throw error
      }
      if (signal?.aborted) {
        throw new AbortError()
      }
      if (error instanceof DOMException && error.name === 'AbortError') {
        throw new AbortError()
      }
      throw error
    }
  }

  /**
   * Generate waveform natively via Rust FFmpeg/swresample, falling back to AudioContext only for non-disk blobs.
   */
  private async generateWaveform(
    mediaId: string,
    blobUrl: string,
    requestId: string,
    onProgress?: (progress: number) => void,
    externalSignal?: AbortSignal,
  ): Promise<CachedWaveform> {
    let localController: AbortController | null = null
    let signal = externalSignal
    let registeredLocally = false
    if (!signal) {
      localController = new AbortController()
      signal = localController.signal
      this.fallbackAbortControllers.set(requestId, localController)
      this.workerRejectors.set(requestId, () => localController?.abort())
      registeredLocally = true
    }

    try {
      try {
        const nativeWaveform = await this.generateNativeWaveform(mediaId, onProgress, { signal })
        if (nativeWaveform) {
          return nativeWaveform
        }
      } catch (err) {
        if (err instanceof AbortError || signal.aborted) {
          throw new AbortError()
        }
        logger.warn(`Native waveform extraction failed for ${mediaId}, falling back to AudioContext`, err)
      }

      return await this.generateWaveformFallback(mediaId, blobUrl, onProgress, signal)
    } finally {
      if (registeredLocally) {
        if (this.fallbackAbortControllers.get(requestId) === localController) {
          this.fallbackAbortControllers.delete(requestId)
        }
        this.workerRejectors.delete(requestId)
      }
    }
  }

  /**
   * Get waveform for a media item
   * Checks memory cache, then IndexedDB, then generates if needed
   */
  async getWaveform(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
  ): Promise<CachedWaveform> {
    // Prefer complete cached waveforms, but keep in-flight generations attached
    // to their running promise so callers do not accidentally "complete" on a
    // partial progressive snapshot.
    const memoryCached = this.getFromMemoryCache(mediaId)
    if (memoryCached?.isComplete && memoryCached.sampleRate === SAMPLES_PER_SECOND) {
      return memoryCached
    }

    // Check for pending request
    const pending = this.pendingRequests.get(mediaId)
    if (pending) {
      return pending.promise
    }

    if (memoryCached && memoryCached.sampleRate === SAMPLES_PER_SECOND) {
      return memoryCached
    }

    // Check OPFS/IndexedDB for persisted waveform
    const tokenAtStart = this.currentGenerationToken(mediaId)
    const storedCached = await this.loadFromStorage(mediaId)
    if (this.currentGenerationToken(mediaId) !== tokenAtStart) {
      throw new AbortError()
    }
    if (storedCached) {
      return storedCached
    }

    // Re-check after storage load to avoid duplicate generation races.
    const pendingAfterStorage = this.pendingRequests.get(mediaId)
    if (pendingAfterStorage) {
      return pendingAfterStorage.promise
    }

    return this.enqueueGeneration(mediaId, blobUrl, onProgress)
  }

  async prepareOverviewWaveform(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
  ): Promise<CachedWaveform | null> {
    const fullMemoryCached = this.getFromMemoryCache(mediaId)
    if (fullMemoryCached?.isComplete && fullMemoryCached.sampleRate === SAMPLES_PER_SECOND) {
      return fullMemoryCached
    }

    const persistedMetadata = await waveformOPFSStorage.getMetadata(mediaId)
    if (persistedMetadata) {
      const overviewLevelIndex = Math.min(
        WAVEFORM_LEVELS.length - 1,
        persistedMetadata.levels.length - 1,
      )
      const level = await this.getDisplayLevel(mediaId, Math.max(0, overviewLevelIndex))
      if (level) {
        return this.makeCachedWaveform(
          level.peaks,
          level.duration,
          level.channels,
          true,
          level.stereo,
          level.maxPeak,
          level.loadedSamples,
          level.sampleRate,
        )
      }
    }

    const pending = this.pendingRequests.get(mediaId)
    if (pending) {
      return pending.promise
    }

    const requestId = `waveform-overview-${++this.workerRequestId}`
    const nativeOverview = await this.generateNativeWaveform(mediaId, onProgress, {
      samplesPerSecond: WAVEFORM_OVERVIEW_SAMPLES_PER_SECOND,
      persistBins: false,
      persistOPFS: true,
    }).catch(() => null)
    if (nativeOverview) {
      return nativeOverview
    }
    return this.generateWaveform(mediaId, blobUrl, requestId, onProgress)
  }

  async prepareVisibleWaveformRange(
    mediaId: string,
    blobUrl: string,
    startTimeSec: number,
    endTimeSec: number,
    pixelsPerSecond: number,
    onProgress?: (progress: number) => void,
  ): Promise<CachedWaveform | null> {
    const fullMemoryCached = this.getFromMemoryCache(mediaId)
    if (fullMemoryCached?.isComplete && fullMemoryCached.sampleRate === SAMPLES_PER_SECOND) {
      return fullMemoryCached
    }

    if (this.pendingRequests.has(mediaId)) {
      return null
    }

    const safeStart = Math.max(0, Math.floor(startTimeSec * 10) / 10)
    const safeEnd = Math.max(safeStart + 0.25, Math.ceil(endTimeSec * 10) / 10)
    const levelIndex = chooseLevelForZoom(pixelsPerSecond)
    const samplesPerSecond = Math.min(
      WAVEFORM_VISIBLE_RANGE_MAX_SAMPLES_PER_SECOND,
      WAVEFORM_LEVELS[levelIndex] ?? WAVEFORM_OVERVIEW_SAMPLES_PER_SECOND,
    )
    const rangeCacheKey = `${mediaId}:${samplesPerSecond}`
    const memoryRange = this.rangeCache.get(rangeCacheKey)
    if (memoryRange) {
      return memoryRange
    }

    const tokenAtStart = this.currentGenerationToken(mediaId)
    const cachedRange = await waveformOPFSStorage.getCachedRange(
      mediaId,
      samplesPerSecond,
      safeStart,
      safeEnd,
    )
    if (this.currentGenerationToken(mediaId) !== tokenAtStart) {
      return null
    }
    if (cachedRange) {
      const wf = this.makeCachedWaveform(
        cachedRange.peaks,
        cachedRange.duration,
        cachedRange.channels,
        false,
        cachedRange.channels >= 2,
        this.computeMaxPeak(cachedRange.peaks),
        cachedRange.peaks.length,
        cachedRange.sampleRate,
      )
      this.rangeCache.add(rangeCacheKey, wf)
      return wf
    }

    const pending = this.pendingRangeRequests.get(rangeCacheKey)
    if (pending) {
      return pending
    }

    const queueKey = `${mediaId}:range:${samplesPerSecond}`
    const request = this.enqueueTask(mediaId, queueKey, async (requestId, signal) => {
      if (signal.aborted || this.currentGenerationToken(mediaId) !== tokenAtStart) {
        throw new AbortError()
      }

      const existingFull = this.getFromMemoryCache(mediaId)
      if (existingFull?.isComplete && existingFull.sampleRate === SAMPLES_PER_SECOND) {
        return existingFull
      }

      const existingRange = this.rangeCache.get(rangeCacheKey)
      if (existingRange) {
        return existingRange
      }

      const persistedRange = await waveformOPFSStorage.getCachedRange(
        mediaId,
        samplesPerSecond,
        safeStart,
        safeEnd,
      )
      if (signal.aborted || this.currentGenerationToken(mediaId) !== tokenAtStart) {
        throw new AbortError()
      }
      if (persistedRange) {
        const wf = this.makeCachedWaveform(
          persistedRange.peaks,
          persistedRange.duration,
          persistedRange.channels,
          false,
          persistedRange.channels >= 2,
          this.computeMaxPeak(persistedRange.peaks),
          persistedRange.peaks.length,
          persistedRange.sampleRate,
        )
        this.rangeCache.add(rangeCacheKey, wf)
        return wf
      }

      const nativeRange = await this.generateNativeWaveform(mediaId, onProgress, {
        samplesPerSecond,
        persistBins: false,
        persistOPFS: false,
        updateMemoryCache: false,
        isComplete: false,
        signal,
      })

      if (signal.aborted || this.currentGenerationToken(mediaId) !== tokenAtStart) {
        throw new AbortError()
      }

      if (nativeRange) {
        this.storageMissMediaIds.delete(mediaId)
        this.rangeCache.add(rangeCacheKey, nativeRange)
        if (nativeRange.duration > 0 && nativeRange.peaks.length > 0) {
          void waveformOPFSStorage
            .saveRange(mediaId, {
              duration: nativeRange.duration,
              channels: nativeRange.channels,
              sampleRate: nativeRange.sampleRate,
              startTime: 0,
              endTime: nativeRange.duration,
              peaks: nativeRange.peaks,
            })
            .catch((error) => {
              logger.warn(`Failed to persist waveform range for ${mediaId}`, error)
            })
        }
        return nativeRange
      }

      // Non-disk blob fallback: decodes full 500Hz waveform and persists to IDB/OPFS.
      return await this.generateWaveform(mediaId, blobUrl, requestId, onProgress, signal)
    })
      .catch((error) => {
        if (!(error instanceof AbortError)) {
          logger.warn(`Visible waveform range generation failed for ${mediaId}`, error)
        }
        return null
      })
      .finally(() => {
        if (this.pendingRangeRequests.get(rangeCacheKey) === request) {
          this.pendingRangeRequests.delete(rangeCacheKey)
        }
      })

    this.pendingRangeRequests.set(rangeCacheKey, request)
    return request
  }

  /**
   * Load an existing waveform without requiring source media access.
   * Checks memory first, then persisted IndexedDB/OPFS/workspace-backed cache.
   * Returns null when the waveform needs generation from the source blob.
   */
  async getCachedWaveform(mediaId: string): Promise<CachedWaveform | null> {
    const memoryCached = this.getFromMemoryCache(mediaId)
    if (memoryCached) {
      return memoryCached
    }

    return this.loadFromStorage(mediaId)
  }

  /**
   * Prefetch waveform in background
   */
  prefetch(mediaId: string, blobUrl?: string | null): void {
    void blobUrl
    // Skip if already cached, pending, known storage miss, or prefetching
    if (
      this.getFromMemoryCache(mediaId) ||
      this.pendingRequests.has(mediaId) ||
      this.storageMissMediaIds.has(mediaId) ||
      this.inFlightPrefetches.has(mediaId)
    ) {
      return
    }

    this.inFlightPrefetches.add(mediaId)
    // Only hydrate persisted peaks. A fresh waveform requires a full-source
    // audio decode, which stays demand-driven from visible clips so scroll
    // prefetch cannot queue long decodes ahead of immediate import/drop work.
    this.loadFromStorage(mediaId)
      .then((loaded) => {
        if (!loaded) {
          this.storageMissMediaIds.add(mediaId)
        }
      })
      .catch((error) => {
        logger.warn('Waveform storage load failed during prefetch:', error)
      })
      .finally(() => {
        this.inFlightPrefetches.delete(mediaId)
      })
  }

  /**
   * Abort pending generation for a media item
   */
  abort(mediaId: string): void {
    const matchingKeys: string[] = []
    for (const [queueKey, pending] of this.pendingQueueRequests) {
      if (queueKey === mediaId || queueKey.startsWith(`${mediaId}:`)) {
        matchingKeys.push(queueKey)
        this.generationQueue = this.generationQueue.filter(
          (queued) => !(queued.queueKey === queueKey && queued.requestId === pending.requestId),
        )
        this.pendingQueueRequests.delete(queueKey)
        this.activeGenerations.delete(queueKey)
        if (queueKey === mediaId) {
          this.pendingRequests.delete(mediaId)
        }

        const fallbackController = this.fallbackAbortControllers.get(pending.requestId)
        fallbackController?.abort()

        const rejector = this.workerRejectors.get(pending.requestId)
        if (rejector) {
          rejector(new AbortError())
        } else {
          pending.reject(new AbortError())
        }
      }
    }

    const fullPending = this.pendingRequests.get(mediaId)
    if (fullPending) {
      this.pendingRequests.delete(mediaId)
      const fallbackController = this.fallbackAbortControllers.get(fullPending.requestId)
      fallbackController?.abort()
      const rejector = this.workerRejectors.get(fullPending.requestId)
      if (rejector) {
        rejector(new AbortError())
      } else {
        fullPending.reject(new AbortError())
      }
    }

    if (matchingKeys.length > 0 || fullPending) {
      this.processGenerationQueue()
    }
  }

  /**
   * Clear waveform for a media item from all caches
   */
  async clearMedia(mediaId: string): Promise<void> {
    // Bump the token first and abort any in-flight generation so late
    // completions can't resurrect cleared memory/IDB/OPFS state.
    this.bumpMediaGeneration(mediaId)
    this.abort(mediaId)
    this.storageMissMediaIds.delete(mediaId)

    // Clear from memory cache (full-res, display levels, and cached ranges)
    this.memoryCache.delete(mediaId)
    for (let levelIndex = 0; levelIndex < WAVEFORM_LEVELS.length; levelIndex++) {
      this.levelCache.delete(this.levelCacheKey(mediaId, levelIndex))
    }
    for (const sampleRate of WAVEFORM_LEVELS) {
      this.rangeCache.delete(`${mediaId}:${sampleRate}`)
    }
    for (const key of this.pendingRangeRequests.keys()) {
      if (key.startsWith(`${mediaId}:`)) {
        this.pendingRangeRequests.delete(key)
      }
    }

    const clearListeners = this.clearCallbacks.get(mediaId)
    if (clearListeners) {
      for (const callback of clearListeners) {
        callback()
      }
    }

    // Clear from OPFS
    await waveformOPFSStorage.delete(mediaId)
    // Also clear IndexedDB waveform bins/meta (and legacy single record).
    await deleteWaveformFromIndexedDB(mediaId).catch((e) => {
      logger.debug('Failed to clear waveform from IndexedDB during cache clear:', mediaId, e)
    })
  }

  /**
   * Clear all cached waveforms
   */
  clearAll(): void {
    // Invalidate every in-flight OPFS/native/JS operation so late completions
    // can't re-insert state we just cleared.
    this.globalGeneration += 1
    this.mediaGeneration.clear()
    this.storageMissMediaIds.clear()
    this.inFlightPrefetches.clear()
    this.memoryCache.clear()
    this.levelCache.clear()
    this.rangeCache.clear()
    this.pendingRangeRequests.clear()
  }

  /**
   * Cleanup
   */
  dispose(): void {
    this.clearAll()
    this.activeConsumerCounts.clear()
    // Clear queue first so abort-triggered processGenerationQueue cannot start
    // new work while we're disposing.
    const queuedItems = this.generationQueue
    this.generationQueue = []
    for (const queued of queuedItems) {
      queued.controller.abort()
      queued.reject(new AbortError())
    }
    const pendingIds = Array.from(this.pendingRequests.keys())
    for (const mediaId of pendingIds) {
      this.abort(mediaId)
    }
    for (const controller of this.fallbackAbortControllers.values()) {
      controller.abort()
    }
    this.fallbackAbortControllers.clear()
    this.activeGenerations.clear()
    this.workerRejectors.clear()
    this.pendingRequests.clear()
    this.pendingQueueRequests.clear()
    this.pendingRangeRequests.clear()
    this.pendingLevelRequests.clear()
    this.updateCallbacks.clear()
    this.clearCallbacks.clear()
  }

  /**
   * Get waveform peaks for a specific time range at appropriate resolution
   * Used for rendering only the visible portion of long audio files
   */
  async getWaveformRange(
    mediaId: string,
    startTime: number,
    endTime: number,
    pixelsPerSecond: number,
  ): Promise<{
    peaks: Float32Array
    sampleRate: number
    startSample: number
  } | null> {
    const levelIndex = chooseLevelForZoom(pixelsPerSecond)
    return waveformOPFSStorage.getLevelRange(mediaId, levelIndex, startTime, endTime)
  }

  /**
   * Get waveform at a specific resolution level
   * Useful for zoom-optimized rendering
   */
  async getWaveformLevel(
    mediaId: string,
    pixelsPerSecond: number,
  ): Promise<{
    peaks: Float32Array
    sampleRate: number
    channels: number
  } | null> {
    const levelIndex = chooseLevelForZoom(pixelsPerSecond)
    return waveformOPFSStorage.getLevel(mediaId, levelIndex)
  }
}

// Singleton instance
export const waveformCache = new WaveformCacheService()

/**
 * Downmix stereo interleaved peaks to mono by taking max(L, R) per sample.
 * Returns the original peaks array unchanged for mono waveforms.
 * Results are cached via WeakMap keyed on the source Float32Array.
 */
const monoPeaksCache = new WeakMap<Float32Array, Float32Array>()

export function getMonoPeaks(waveform: CachedWaveform): Float32Array {
  if (!waveform.stereo) return waveform.peaks

  // Only use cache for complete waveforms — progressive loading mutates the
  // peaks Float32Array in-place, so a cached derivation would be stale.
  if (waveform.isComplete) {
    const cached = monoPeaksCache.get(waveform.peaks)
    if (cached) return cached
  }

  const perChannel = waveform.peaks.length / 2
  const mono = new Float32Array(perChannel)
  for (let i = 0; i < perChannel; i++) {
    mono[i] = Math.max(waveform.peaks[i * 2] ?? 0, waveform.peaks[i * 2 + 1] ?? 0)
  }

  if (waveform.isComplete) {
    monoPeaksCache.set(waveform.peaks, mono)
  }

  return mono
}
