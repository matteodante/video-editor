import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/_legacy/infrastructure/storage', () => ({
  deleteGifFrames: vi.fn(async () => undefined),
  getGifFrames: vi.fn(async () => null),
  saveGifFrames: vi.fn(async () => undefined),
  clearAllGifFrames: vi.fn(async () => undefined),
}))

vi.mock('gifuct-js', () => ({
  parseGIF: vi.fn(() => ({ lsd: { width: 16, height: 16 } })),
  decompressFrames: vi.fn(() => {
    const patch = new Uint8ClampedArray(16 * 16 * 4)
    return Array.from({ length: 22 }, () => ({
      dims: { left: 0, top: 0, width: 16, height: 16 },
      patch,
      delay: 100,
      disposalType: 0,
    }))
  }),
}))

import { gifFrameCache, type CachedGifFrames } from './gif-frame-cache'

function makeFakeBitmap() {
  return {
    width: 100,
    height: 100,
    close: vi.fn(),
  } as unknown as ImageBitmap
}

describe('GifFrameCacheService', () => {
  const originalDocument = globalThis.document
  const originalFetch = globalThis.fetch
  const originalCreateImageBitmap = globalThis.createImageBitmap
  const originalImageData = globalThis.ImageData

  beforeEach(() => {
    gifFrameCache.dispose()
  })

  afterEach(() => {
    gifFrameCache.dispose()
    globalThis.document = originalDocument
    globalThis.fetch = originalFetch
    globalThis.createImageBitmap = originalCreateImageBitmap
    globalThis.ImageData = originalImageData
    vi.restoreAllMocks()
  })

  it('deletes existing entry before eviction so shared progressive bitmaps are not closed and size stays non-negative', () => {
    const cacheAny = gifFrameCache as unknown as {
      addToMemoryCache: (id: string, data: CachedGifFrames) => void
      memoryCache: Map<string, CachedGifFrames>
      currentCacheSize: number
    }

    const otherBitmap = makeFakeBitmap()
    cacheAny.addToMemoryCache('other', {
      frames: [otherBitmap],
      blobs: [new Blob()],
      durations: [100],
      cumulativeDelays: [0, 100],
      totalDuration: 100,
      width: 100,
      height: 100,
      sizeBytes: 120 * 1024 * 1024,
      lastAccessed: 1,
      isComplete: true,
    })

    const sharedBitmap1 = makeFakeBitmap()
    const sharedBitmap2 = makeFakeBitmap()
    const replacedBitmap = makeFakeBitmap()

    cacheAny.addToMemoryCache('gif-1', {
      frames: [sharedBitmap1, replacedBitmap],
      blobs: [new Blob(), new Blob()],
      durations: [100, 100],
      cumulativeDelays: [0, 100, 200],
      totalDuration: 200,
      width: 100,
      height: 100,
      sizeBytes: 90 * 1024 * 1024,
      lastAccessed: 2,
      isComplete: false,
    })

    cacheAny.addToMemoryCache('gif-1', {
      frames: [sharedBitmap1, sharedBitmap2],
      blobs: [new Blob(), new Blob()],
      durations: [100, 100],
      cumulativeDelays: [0, 100, 200],
      totalDuration: 200,
      width: 100,
      height: 100,
      sizeBytes: 150 * 1024 * 1024,
      lastAccessed: 3,
      isComplete: true,
    })

    expect(sharedBitmap1.close).not.toHaveBeenCalled()
    expect(sharedBitmap2.close).not.toHaveBeenCalled()
    expect(replacedBitmap.close).toHaveBeenCalledTimes(1)
    expect(otherBitmap.close).toHaveBeenCalledTimes(1)
    expect(cacheAny.currentCacheSize).toBe(150 * 1024 * 1024)
    expect(cacheAny.memoryCache.get('gif-1')?.isComplete).toBe(true)
  })

  it('removes partial intermediate entries on abort(mediaId)', () => {
    const cacheAny = gifFrameCache as unknown as {
      addToMemoryCache: (id: string, data: CachedGifFrames) => void
      memoryCache: Map<string, CachedGifFrames>
      currentCacheSize: number
    }

    const bitmap = makeFakeBitmap()
    cacheAny.addToMemoryCache('gif-partial', {
      frames: [bitmap],
      blobs: [new Blob()],
      durations: [100],
      cumulativeDelays: [0, 100],
      totalDuration: 100,
      width: 100,
      height: 100,
      sizeBytes: 1024,
      lastAccessed: 10,
      isComplete: false,
    })

    gifFrameCache.abort('gif-partial')

    expect(cacheAny.memoryCache.has('gif-partial')).toBe(false)
    expect(cacheAny.currentCacheSize).toBe(0)
    expect(bitmap.close).toHaveBeenCalledTimes(1)
  })

  it('cleans up partial intermediate memoryCache entry when progressive extraction throws', async () => {
    const cacheAny = gifFrameCache as unknown as {
      memoryCache: Map<string, CachedGifFrames>
      currentCacheSize: number
    }

    const createdBitmaps: ReturnType<typeof makeFakeBitmap>[] = []
    let frameCalls = 0
    globalThis.fetch = vi.fn(async () => ({
      arrayBuffer: async () => new ArrayBuffer(8),
    })) as unknown as typeof fetch
    globalThis.ImageData = class FakeImageData {
      constructor(
        public data: Uint8ClampedArray,
        public width: number,
        public height: number,
      ) {}
    } as unknown as typeof ImageData
    globalThis.createImageBitmap = vi.fn(async () => {
      frameCalls += 1
      if (frameCalls === 21) {
        throw new Error('decode boom')
      }
      const bmp = makeFakeBitmap()
      createdBitmaps.push(bmp)
      return bmp
    }) as unknown as typeof createImageBitmap
    globalThis.document = {
      createElement: () => ({
        width: 16,
        height: 16,
        getContext: () => ({
          clearRect: vi.fn(),
          putImageData: vi.fn(),
          drawImage: vi.fn(),
          getImageData: vi.fn(() => new ImageData(new Uint8ClampedArray(16 * 16 * 4), 16, 16)),
        }),
        toBlob: (cb: (b: Blob | null) => void) => cb(new Blob([new Uint8Array(32)])),
      }),
    } as unknown as Document

    await expect(gifFrameCache.getGifFrames('gif-fail', 'blob:gif')).rejects.toThrow('decode boom')

    expect(cacheAny.memoryCache.has('gif-fail')).toBe(false)
    expect(cacheAny.currentCacheSize).toBe(0)
    expect(createdBitmaps).toHaveLength(20)
    for (const bmp of createdBitmaps) {
      expect(bmp.close).toHaveBeenCalledTimes(1)
    }
  })
})
