import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/_legacy/infrastructure/storage/workspace-fs/root', () => ({
  requireWorkspaceRoot: vi.fn(() => '/mock-workspace'),
}))

vi.mock('@/_legacy/infrastructure/storage/workspace-fs/fs-primitives', () => ({
  readBlob: vi.fn(async () => null),
  readDirectoryFiles: vi.fn(async () => []),
  readJson: vi.fn(async () => null),
  writeBlob: vi.fn(async () => undefined),
  writeJsonAtomic: vi.fn(async () => undefined),
  removeEntry: vi.fn(async () => undefined),
  listDirectory: vi.fn(async () => []),
}))

vi.mock('@/_legacy/infrastructure/storage/cache-version', () => ({
  getCacheMigration: vi.fn(() => ({
    needsMigration: false,
    oldVersion: 1,
    newVersion: 1,
    markComplete: vi.fn(),
  })),
}))

import { filmstripCache } from './filmstrip-cache'
import { filmstripStorage } from './filmstrip-storage'
import {
  clearDecodedFilmstripImages,
  getDecodedFilmstripImage,
  invalidateFilmstripImage,
  subscribeFilmstripImage,
} from '../components/clip-filmstrip/filmstrip-image-cache'

describe('filmstrip-cache, filmstrip-image-cache, and filmstrip-storage', () => {
  beforeEach(async () => {
    await filmstripCache.dispose()
    clearDecodedFilmstripImages()
    filmstripCache.setMediaPathResolver(() => '/media/test.mp4')
  })

  afterEach(async () => {
    await filmstripCache.dispose()
    clearDecodedFilmstripImages()
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
  })

  it('matches returned native tiles by timestamp, marks unreturned targets unavailable, and reaches isComplete=true', async () => {
    const extractFilmstrip = vi.fn(
      async (_mediaId: string, _path: string, timestamps: readonly number[]) => {
        if (timestamps.includes(10)) {
          // Index 11 is skipped (EOF / missing frame) -> only 10 and 12 return!
          return [
            { timestamp: 10, width: 160, height: 90, url: 'droneclean://frame_10000_160x90.png' },
            { timestamp: 12, width: 160, height: 90, url: 'droneclean://frame_12000_160x90.png' },
          ]
        }
        return timestamps.map((ts) => ({
          timestamp: ts,
          width: 160,
          height: 90,
          url: `droneclean://frame_${Math.round(ts * 1000)}_160x90.png`,
        }))
      },
    )
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { media: { extractFilmstrip } },
    }

    const first = await filmstripCache.getFilmstrip('m1', 'blob:m1', 100, undefined, undefined, {
      targetFrameIndices: [10, 11, 12],
    })

    expect(first.isComplete).toBe(true)
    expect(first.progress).toBe(100)
    expect(first.frames.map((f) => [f.index, f.url])).toEqual([
      [10, 'droneclean://frame_10000_160x90.png'],
      [12, 'droneclean://frame_12000_160x90.png'],
    ])

    // Re-requesting [10, 11, 12] must not re-extract known unavailable frame 11.
    const cachedAgain = await filmstripCache.getFilmstrip('m1', 'blob:m1', 100, undefined, undefined, {
      targetFrameIndices: [10, 11, 12],
    })
    expect(extractFilmstrip).toHaveBeenCalledTimes(1)
    expect(cachedAgain.isComplete).toBe(true)

    // Subsequent pan/zoom requesting [50, 51] must extract distinct tiles and merge cleanly.
    await filmstripCache.getFilmstrip('m1', 'blob:m1', 100, undefined, undefined, {
      targetFrameIndices: [50, 51],
    })
    await vi.waitFor(() => {
      const current = filmstripCache.getFromCacheSync('m1')
      expect(current?.isExtracting).toBe(false)
      expect(current?.isComplete).toBe(true)
    })
    const second = filmstripCache.getFromCacheSync('m1')!
    expect(extractFilmstrip).toHaveBeenCalledTimes(2)
    expect(second.frames.map((f) => [f.index, f.url])).toEqual([
      [10, 'droneclean://frame_10000_160x90.png'],
      [12, 'droneclean://frame_12000_160x90.png'],
      [50, 'droneclean://frame_50000_160x90.png'],
      [51, 'droneclean://frame_51000_160x90.png'],
    ])
  })

  it('refcounts active consumers so releasing one split clip does not abort a visible sibling', async () => {
    let resolveExtract!: (tiles: Array<{ timestamp: number; width: number; height: number; url: string }>) => void
    const extractFilmstrip = vi.fn(
      () =>
        new Promise<Array<{ timestamp: number; width: number; height: number; url: string }>>(
          (resolve) => {
            resolveExtract = resolve
          },
        ),
    )
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { media: { extractFilmstrip } },
    }

    const releaseClipA = filmstripCache.acquireConsumer('shared-media')
    const releaseClipB = filmstripCache.acquireConsumer('shared-media')

    const promise = filmstripCache.getFilmstrip('shared-media', 'blob:shared', 10, undefined, undefined, {
      targetFrameIndices: [0, 1],
    })
    await vi.waitFor(() => {
      expect(extractFilmstrip).toHaveBeenCalledTimes(1)
    })
    expect(filmstripCache.hasPendingExtraction('shared-media')).toBe(true)

    // Clip A scrolls offscreen while Clip B remains visible.
    releaseClipA()
    expect(filmstripCache.hasPendingExtraction('shared-media')).toBe(true)

    resolveExtract([
      { timestamp: 0, width: 160, height: 90, url: 'droneclean://frame_0_160x90.png' },
      { timestamp: 1, width: 160, height: 90, url: 'droneclean://frame_1000_160x90.png' },
    ])
    const settled = await promise
    expect(settled.isComplete).toBe(true)
    expect(settled.frames).toHaveLength(2)

    releaseClipB()
  })

  it('retries errored decodedImages entries and invalidates stale entries cleanly', () => {
    const created: Array<{
      src: string
      onload: (() => void) | null
      onerror: (() => void) | null
      decoding: string
    }> = []
    class MockImage {
      src = ''
      decoding = ''
      onload: (() => void) | null = null
      onerror: (() => void) | null = null
      constructor() {
        created.push(this)
      }
    }
    ;(globalThis as { Image?: unknown }).Image = MockImage

    const onChange1 = vi.fn()
    const onError1 = vi.fn()
    const unsub1 = subscribeFilmstripImage('droneclean://tile.png', onChange1, onError1)
    expect(created).toHaveLength(1)
    created[0]!.onerror?.()
    expect(onError1).toHaveBeenCalledTimes(1)
    unsub1()

    // Second subscriber must create a fresh Image rather than staying poisoned on error.
    const onChange2 = vi.fn()
    const onError2 = vi.fn()
    const unsub2 = subscribeFilmstripImage('droneclean://tile.png', onChange2, onError2)
    expect(created).toHaveLength(2)
    created[1]!.onload?.()
    expect(onChange2).toHaveBeenCalledTimes(1)
    expect(getDecodedFilmstripImage('droneclean://tile.png')).toBe(created[1])

    invalidateFilmstripImage('droneclean://tile.png')
    expect(getDecodedFilmstripImage('droneclean://tile.png')).toBeNull()
    unsub2()
  })

  it('resets filmstripStorage legacyInitPromise after OPFS error so subsequent calls recover', async () => {
    let calls = 0
    const fakeDirHandle = {
      getDirectoryHandle: vi.fn(async () => fakeDirHandle),
      values: async function* () {},
    }
    vi.stubGlobal('navigator', {
      storage: {
        getDirectory: vi.fn(async () => {
          calls += 1
          if (calls === 1) {
            throw new Error('transient OPFS lock')
          }
          return fakeDirHandle
        }),
      },
    })
    ;(filmstripStorage as unknown as { legacyInitPromise: Promise<unknown> | null }).legacyInitPromise = null

    const first = await (
      filmstripStorage as unknown as { getLegacyFilmstripRoot: () => Promise<unknown> }
    ).getLegacyFilmstripRoot()
    expect(first).toBeNull()

    const second = await (
      filmstripStorage as unknown as { getLegacyFilmstripRoot: () => Promise<unknown> }
    ).getLegacyFilmstripRoot()
    expect(second).toBe(fakeDirHandle)
    expect(calls).toBe(2)
  })
})
