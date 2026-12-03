import {
  deleteGifFrames,
  getGifFrames as getGifFramesFromDB,
  saveGifFrames,
} from '@/_legacy/infrastructure/storage'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('GifFrameCache')
import type { GifFrameData } from '../../../types/storage'
import { parseGIF, decompressFrames } from 'gifuct-js'

const MAX_CACHE_SIZE_BYTES = 200 * 1024 * 1024

const FRAMES_PER_BATCH = 20

export interface CachedGifFrames {
  frames: ImageBitmap[]
  blobs: Blob[]
  durations: number[]
  cumulativeDelays: number[]
  totalDuration: number
  width: number
  height: number
  sizeBytes: number
  lastAccessed: number
  isComplete: boolean
}

interface PendingRequest {
  promise: Promise<CachedGifFrames>
  abortController: AbortController
}

type GifFrameUpdateCallback = (gifFrames: CachedGifFrames) => void

class GifFrameCacheService {
  private memoryCache = new Map<string, CachedGifFrames>()
  private currentCacheSize = 0
  private pendingRequests = new Map<string, PendingRequest>()
  private activeExtractions = new Map<string, { aborted: boolean }>()
  private updateCallbacks = new Map<string, Set<GifFrameUpdateCallback>>()
  private mediaGeneration = new Map<string, number>()
  private globalGeneration = 0

  private currentGenerationToken(mediaId: string): string {
    return `${this.globalGeneration}:${this.mediaGeneration.get(mediaId) ?? 0}`
  }

  private bumpMediaGeneration(mediaId: string): void {
    this.mediaGeneration.set(mediaId, (this.mediaGeneration.get(mediaId) ?? 0) + 1)
  }

  private closeBitmapSafely(bitmap: ImageBitmap): void {
    try {
      bitmap.close()
    } catch {
      // Already closed or detached.
    }
  }

  private removeIncompleteMemoryEntry(
    mediaId: string,
    options: { closeBitmaps?: boolean } = {},
  ): void {
    const existing = this.memoryCache.get(mediaId)
    if (!existing || existing.isComplete) return
    this.memoryCache.delete(mediaId)
    this.currentCacheSize = Math.max(0, this.currentCacheSize - existing.sizeBytes)
    if (options.closeBitmaps !== false) {
      for (const bitmap of existing.frames) {
        this.closeBitmapSafely(bitmap)
      }
    }
  }

  subscribe(mediaId: string, callback: GifFrameUpdateCallback): () => void {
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

  private notifyUpdate(mediaId: string, gifFrames: CachedGifFrames): void {
    const callbacks = this.updateCallbacks.get(mediaId)
    if (callbacks) {
      for (const callback of callbacks) {
        callback(gifFrames)
      }
    }
  }

  private getFromMemoryCache(mediaId: string): CachedGifFrames | null {
    const cached = this.memoryCache.get(mediaId)

    if (cached) {
      cached.lastAccessed = Date.now()
      return cached
    }

    return null
  }

  private addToMemoryCache(mediaId: string, data: CachedGifFrames): void {
    const existing = this.memoryCache.get(mediaId)
    if (existing) {
      this.memoryCache.delete(mediaId)
      this.currentCacheSize = Math.max(0, this.currentCacheSize - existing.sizeBytes)
      const retainedBitmaps = new Set(data.frames)
      for (const bitmap of existing.frames) {
        if (!retainedBitmaps.has(bitmap)) {
          this.closeBitmapSafely(bitmap)
        }
      }
    }

    while (
      this.currentCacheSize + data.sizeBytes > MAX_CACHE_SIZE_BYTES &&
      this.memoryCache.size > 0
    ) {
      this.evictOldest()
    }

    this.memoryCache.set(mediaId, data)
    this.currentCacheSize += data.sizeBytes
  }

  private evictOldest(): void {
    let oldestKey: string | null = null
    let oldestTime = Infinity

    for (const [key, entry] of this.memoryCache) {
      if (entry.lastAccessed < oldestTime) {
        oldestTime = entry.lastAccessed
        oldestKey = key
      }
    }

    if (oldestKey) {
      const entry = this.memoryCache.get(oldestKey)
      if (entry) {
        for (const bitmap of entry.frames) {
          this.closeBitmapSafely(bitmap)
        }
        this.currentCacheSize = Math.max(0, this.currentCacheSize - entry.sizeBytes)
        this.memoryCache.delete(oldestKey)
      }
    }
  }

  private computeCumulativeDelays(durations: number[]): number[] {
    const cumulative = [0]
    let sum = 0
    for (const d of durations) {
      sum += d
      cumulative.push(sum)
    }
    return cumulative
  }

  getFrameAtTime(cached: CachedGifFrames, timeMs: number): { frame: ImageBitmap; index: number } {
    const { cumulativeDelays, frames, totalDuration } = cached

    if (frames.length === 0) {
      throw new Error('No frames available')
    }

    const normalizedTime =
      totalDuration > 0 ? ((timeMs % totalDuration) + totalDuration) % totalDuration : 0

    let left = 0
    let right = cumulativeDelays.length - 2

    while (left < right) {
      const mid = Math.floor((left + right + 1) / 2)
      if (cumulativeDelays[mid]! <= normalizedTime) {
        left = mid
      } else {
        right = mid - 1
      }
    }

    return { frame: frames[left]!, index: left }
  }

  private async extractGifFrames(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
    signal?: AbortSignal,
  ): Promise<CachedGifFrames> {
    const extractionState = { aborted: Boolean(signal?.aborted) }
    this.activeExtractions.set(mediaId, extractionState)
    const tokenAtStart = this.currentGenerationToken(mediaId)
    const imageBitmaps: ImageBitmap[] = []
    const isAborted = () =>
      extractionState.aborted ||
      Boolean(signal?.aborted) ||
      this.currentGenerationToken(mediaId) !== tokenAtStart

    try {
      if (isAborted()) {
        throw new Error('Aborted')
      }
      onProgress?.(5)

      const response = await fetch(blobUrl, signal ? { signal } : undefined)
      const arrayBuffer = await response.arrayBuffer()

      if (isAborted()) {
        throw new Error('Aborted')
      }

      onProgress?.(15)

      const gif = parseGIF(arrayBuffer)
      const rawFrames = decompressFrames(gif, true)

      if (isAborted()) {
        throw new Error('Aborted')
      }

      onProgress?.(25)

      const canvas = document.createElement('canvas')
      canvas.width = gif.lsd.width
      canvas.height = gif.lsd.height
      const ctx = canvas.getContext('2d')

      if (!ctx) {
        throw new Error('Failed to get 2D context')
      }

      const tempCanvas = document.createElement('canvas')
      const tempCtx = tempCanvas.getContext('2d')

      if (!tempCtx) {
        throw new Error('Failed to get 2D context for temp canvas')
      }

      const blobs: Blob[] = []
      const durations: number[] = []
      let sizeBytes = 0
      let lastUpdateCount = 0

      let previousDisposalType = 0
      let previousDims = { left: 0, top: 0, width: 0, height: 0 }
      let savedImageData: ImageData | null = null

      for (let i = 0; i < rawFrames.length; i++) {
        if (isAborted()) {
          throw new Error('Aborted')
        }

        const frame = rawFrames[i]!

        if (i > 0) {
          if (previousDisposalType === 2) {
            ctx.clearRect(
              previousDims.left,
              previousDims.top,
              previousDims.width,
              previousDims.height,
            )
          } else if (previousDisposalType === 3 && savedImageData) {
            ctx.putImageData(savedImageData, 0, 0)
          }
        }

        if (frame.disposalType === 3) {
          savedImageData = ctx.getImageData(0, 0, canvas.width, canvas.height)
        }

        tempCanvas.width = frame.dims.width
        tempCanvas.height = frame.dims.height
        const imageData = new ImageData(
          new Uint8ClampedArray(frame.patch),
          frame.dims.width,
          frame.dims.height,
        )
        tempCtx.putImageData(imageData, 0, 0)
        ctx.drawImage(tempCanvas, frame.dims.left, frame.dims.top)

        previousDisposalType = frame.disposalType
        previousDims = frame.dims

        const blob = await new Promise<Blob>((resolve, reject) => {
          canvas.toBlob((b) => {
            if (b) resolve(b)
            else reject(new Error('Failed to create blob'))
          }, 'image/png')
        })

        if (isAborted()) {
          throw new Error('Aborted')
        }

        const bitmap = await createImageBitmap(blob)
        imageBitmaps.push(bitmap)
        blobs.push(blob)
        // gifuct-js returns delay in milliseconds (not centiseconds as per GIF spec)
        const delay = frame.delay > 0 ? frame.delay : 100
        durations.push(delay)
        sizeBytes += blob.size

        if (isAborted()) {
          throw new Error('Aborted')
        }

        const progress = 25 + Math.round((i / rawFrames.length) * 65)
        onProgress?.(Math.min(progress, 90))

        if (imageBitmaps.length - lastUpdateCount >= FRAMES_PER_BATCH) {
          lastUpdateCount = imageBitmaps.length

          const cumulativeDelays = this.computeCumulativeDelays(durations)
          const intermediate: CachedGifFrames = {
            frames: [...imageBitmaps],
            blobs: [...blobs],
            durations: [...durations],
            cumulativeDelays,
            totalDuration: cumulativeDelays[cumulativeDelays.length - 1]!,
            width: gif.lsd.width,
            height: gif.lsd.height,
            sizeBytes,
            lastAccessed: Date.now(),
            isComplete: false,
          }

          this.addToMemoryCache(mediaId, intermediate)
          this.notifyUpdate(mediaId, intermediate)
        }
      }

      if (isAborted()) {
        throw new Error('Aborted')
      }

      onProgress?.(95)

      const cumulativeDelays = this.computeCumulativeDelays(durations)
      const cached: CachedGifFrames = {
        frames: imageBitmaps,
        blobs,
        durations,
        cumulativeDelays,
        totalDuration: cumulativeDelays[cumulativeDelays.length - 1]!,
        width: gif.lsd.width,
        height: gif.lsd.height,
        sizeBytes,
        lastAccessed: Date.now(),
        isComplete: true,
      }

      this.addToMemoryCache(mediaId, cached)
      this.notifyUpdate(mediaId, cached)

      try {
        if (!isAborted()) {
          const gifFrameData: GifFrameData = {
            id: mediaId,
            mediaId,
            frames: blobs,
            durations,
            totalDuration: cached.totalDuration,
            width: gif.lsd.width,
            height: gif.lsd.height,
            frameCount: blobs.length,
            createdAt: Date.now(),
          }
          await saveGifFrames(gifFrameData)
        }
      } catch (err) {
        logger.warn('Failed to persist GIF frames to IndexedDB:', err)
      }

      onProgress?.(100)

      return cached
    } catch (err) {
      this.removeIncompleteMemoryEntry(mediaId, { closeBitmaps: false })
      for (const bitmap of imageBitmaps) {
        this.closeBitmapSafely(bitmap)
      }
      throw err
    } finally {
      if (this.activeExtractions.get(mediaId) === extractionState) {
        this.activeExtractions.delete(mediaId)
      }
    }
  }

  private async loadFromIndexedDB(mediaId: string): Promise<CachedGifFrames | null> {
    try {
      const stored = await getGifFramesFromDB(mediaId)
      if (!stored || !stored.frames || stored.frames.length === 0) {
        return null
      }

      const imageBitmaps: ImageBitmap[] = []
      let sizeBytes = 0

      for (const blob of stored.frames) {
        const bitmap = await createImageBitmap(blob)
        imageBitmaps.push(bitmap)
        sizeBytes += blob.size
      }

      const cumulativeDelays = this.computeCumulativeDelays(stored.durations)
      const cached: CachedGifFrames = {
        frames: imageBitmaps,
        blobs: stored.frames,
        durations: stored.durations,
        cumulativeDelays,
        totalDuration: stored.totalDuration,
        width: stored.width,
        height: stored.height,
        sizeBytes,
        lastAccessed: Date.now(),
        isComplete: true,
      }

      return cached
    } catch (err) {
      logger.warn('Failed to load GIF frames from IndexedDB:', err)
      return null
    }
  }

  async getGifFrames(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
  ): Promise<CachedGifFrames> {
    const memoryCached = this.getFromMemoryCache(mediaId)
    if (memoryCached) {
      return memoryCached
    }

    const pending = this.pendingRequests.get(mediaId)
    if (pending) {
      return pending.promise
    }

    const tokenAtStart = this.currentGenerationToken(mediaId)
    const stored = await this.loadFromIndexedDB(mediaId)
    if (stored) {
      if (this.currentGenerationToken(mediaId) !== tokenAtStart) {
        for (const bitmap of stored.frames) {
          this.closeBitmapSafely(bitmap)
        }
        throw new Error('Aborted')
      }
      this.addToMemoryCache(mediaId, stored)
      this.notifyUpdate(mediaId, stored)
      return stored
    }

    const abortController = new AbortController()
    const promise = this.extractGifFrames(mediaId, blobUrl, onProgress, abortController.signal)

    this.pendingRequests.set(mediaId, { promise, abortController })

    try {
      const result = await promise
      return result
    } finally {
      this.pendingRequests.delete(mediaId)
    }
  }

  private async extractWebpFrames(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
    signal?: AbortSignal,
  ): Promise<CachedGifFrames> {
    if (typeof ImageDecoder === 'undefined') {
      throw new Error('ImageDecoder API not available')
    }

    const extractionState = { aborted: Boolean(signal?.aborted) }
    this.activeExtractions.set(mediaId, extractionState)
    const tokenAtStart = this.currentGenerationToken(mediaId)
    const isAborted = () =>
      extractionState.aborted ||
      Boolean(signal?.aborted) ||
      this.currentGenerationToken(mediaId) !== tokenAtStart

    const frames: ImageBitmap[] = []
    let decoder: ImageDecoder | null = null

    try {
      if (isAborted()) {
        throw new Error('Aborted')
      }
      onProgress?.(5)

      const response = await fetch(blobUrl, { signal })
      if (!response.ok || !response.body) {
        throw new Error('Failed to fetch WebP')
      }

      decoder = new ImageDecoder({
        data: response.body,
        type: 'image/webp',
      })

      await decoder.completed

      if (isAborted()) {
        decoder.close()
        decoder = null
        throw new Error('Aborted')
      }

      onProgress?.(15)

      const track = decoder.tracks.selectedTrack
      if (!track || !track.animated || track.frameCount <= 1) {
        decoder.close()
        decoder = null
        throw new Error('WebP is not animated')
      }

      const frameCount = track.frameCount
      const blobs: Blob[] = []
      const durations: number[] = []
      let sizeBytes = 0
      let lastUpdateCount = 0

      for (let i = 0; i < frameCount; i++) {
        if (isAborted()) {
          decoder.close()
          decoder = null
          throw new Error('Aborted')
        }

        const result = await decoder.decode({ frameIndex: i })
        const videoFrame = result.image

        try {
          const bitmap = await createImageBitmap(videoFrame)
          frames.push(bitmap)

          const durationMs = videoFrame.duration ? videoFrame.duration / 1000 : 100
          durations.push(durationMs)

          sizeBytes += bitmap.width * bitmap.height * 4
          blobs.push(new Blob())
        } finally {
          videoFrame.close()
        }

        if (isAborted()) {
          decoder.close()
          decoder = null
          throw new Error('Aborted')
        }

        const progress = 15 + Math.round((i / frameCount) * 80)
        onProgress?.(Math.min(progress, 95))

        if (frames.length - lastUpdateCount >= FRAMES_PER_BATCH) {
          lastUpdateCount = frames.length

          const cumulativeDelays = this.computeCumulativeDelays(durations)
          const intermediate: CachedGifFrames = {
            frames: [...frames],
            blobs: [...blobs],
            durations: [...durations],
            cumulativeDelays,
            totalDuration: cumulativeDelays[cumulativeDelays.length - 1]!,
            width: frames[0]?.width ?? 0,
            height: frames[0]?.height ?? 0,
            sizeBytes,
            lastAccessed: Date.now(),
            isComplete: false,
          }

          this.addToMemoryCache(mediaId, intermediate)
          this.notifyUpdate(mediaId, intermediate)
        }
      }

      decoder.close()
      decoder = null

      if (isAborted()) {
        throw new Error('Aborted')
      }

      onProgress?.(95)

      const cumulativeDelays = this.computeCumulativeDelays(durations)
      const cached: CachedGifFrames = {
        frames,
        blobs,
        durations,
        cumulativeDelays,
        totalDuration: cumulativeDelays[cumulativeDelays.length - 1]!,
        width: frames[0]?.width ?? 0,
        height: frames[0]?.height ?? 0,
        sizeBytes,
        lastAccessed: Date.now(),
        isComplete: true,
      }

      this.addToMemoryCache(mediaId, cached)
      this.notifyUpdate(mediaId, cached)

      onProgress?.(100)

      return cached
    } catch (err) {
      this.removeIncompleteMemoryEntry(mediaId, { closeBitmaps: false })
      for (const bitmap of frames) {
        this.closeBitmapSafely(bitmap)
      }
      if (decoder) {
        decoder.close()
      }
      throw err
    } finally {
      if (this.activeExtractions.get(mediaId) === extractionState) {
        this.activeExtractions.delete(mediaId)
      }
    }
  }

  async getWebpFrames(
    mediaId: string,
    blobUrl: string,
    onProgress?: (progress: number) => void,
  ): Promise<CachedGifFrames> {
    const memoryCached = this.getFromMemoryCache(mediaId)
    if (memoryCached) {
      return memoryCached
    }

    const pending = this.pendingRequests.get(mediaId)
    if (pending) {
      return pending.promise
    }

    const abortController = new AbortController()
    const promise = this.extractWebpFrames(mediaId, blobUrl, onProgress, abortController.signal)

    this.pendingRequests.set(mediaId, { promise, abortController })

    try {
      const result = await promise
      return result
    } finally {
      this.pendingRequests.delete(mediaId)
    }
  }

  abort(mediaId: string): void {
    const pending = this.pendingRequests.get(mediaId)
    if (pending) {
      pending.abortController.abort()
    }
    const state = this.activeExtractions.get(mediaId)
    if (state) {
      state.aborted = true
    }
    this.removeIncompleteMemoryEntry(mediaId)
  }

  async clearMedia(mediaId: string): Promise<void> {
    this.bumpMediaGeneration(mediaId)
    this.abort(mediaId)
    const entry = this.memoryCache.get(mediaId)
    if (entry) {
      for (const bitmap of entry.frames) {
        this.closeBitmapSafely(bitmap)
      }
      this.currentCacheSize = Math.max(0, this.currentCacheSize - entry.sizeBytes)
      this.memoryCache.delete(mediaId)
    }

    await deleteGifFrames(mediaId)
  }

  clearAll(): void {
    this.globalGeneration += 1
    this.mediaGeneration.clear()
    for (const entry of this.memoryCache.values()) {
      for (const bitmap of entry.frames) {
        this.closeBitmapSafely(bitmap)
      }
    }

    this.memoryCache.clear()
    this.currentCacheSize = 0
  }

  dispose(): void {
    for (const pending of this.pendingRequests.values()) {
      pending.abortController.abort()
    }
    this.pendingRequests.clear()
    for (const state of this.activeExtractions.values()) {
      state.aborted = true
    }
    this.activeExtractions.clear()
    this.clearAll()
    this.updateCallbacks.clear()
  }
}

export const gifFrameCache = new GifFrameCacheService()

declare global {
  interface Window {
    __gifFrameCache?: GifFrameCacheService
    __clearAllGifCache?: () => Promise<void>
  }
}

if (import.meta.env.DEV && typeof window !== 'undefined') {
  window.__gifFrameCache = gifFrameCache

  window.__clearAllGifCache = async () => {
    gifFrameCache.clearAll()
    const { clearAllGifFrames } = await import('@/_legacy/infrastructure/storage')
    await clearAllGifFrames()
    logger.debug('[GifFrameCache] All caches cleared')
  }
}
