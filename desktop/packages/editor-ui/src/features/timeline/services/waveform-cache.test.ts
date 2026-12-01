import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/_legacy/infrastructure/storage', () => ({
  getWaveform: vi.fn(async () => null),
  getWaveformRecord: vi.fn(async () => null),
  getWaveformMeta: vi.fn(async () => null),
  getWaveformBins: vi.fn(async () => []),
  saveWaveformBin: vi.fn(async () => undefined),
  saveWaveformMeta: vi.fn(async () => undefined),
  deleteWaveform: vi.fn(async () => undefined),
}))

vi.mock('@/_legacy/infrastructure/storage/cache-version', () => ({
  getCacheMigration: vi.fn(() => ({
    needsMigration: false,
    oldVersion: 1,
    newVersion: 1,
    markComplete: vi.fn(),
  })),
}))

vi.mock('@/_legacy/infrastructure/storage/workspace-fs/cache-mirror', () => ({
  mirrorBytesToWorkspace: vi.fn(async () => undefined),
  readWorkspaceBlob: vi.fn(async () => null),
  removeWorkspaceCacheEntry: vi.fn(async () => undefined),
}))

import { waveformCache } from './waveform-cache'
import { waveformOPFSStorage } from './waveform-opfs-storage'

function createFakeOpfsDir() {
  const files = new Map<string, ArrayBuffer>()
  const dirHandle = {
    getDirectoryHandle: vi.fn(async () => dirHandle),
    getFileHandle: vi.fn(async (name: string, opts?: { create?: boolean }) => {
      if (!files.has(name) && !opts?.create) {
        const err = new Error(`NotFoundError: ${name}`)
        err.name = 'NotFoundError'
        throw err
      }
      if (!files.has(name)) {
        files.set(name, new ArrayBuffer(0))
      }
      return {
        getFile: async () => {
          const buf = files.get(name) ?? new ArrayBuffer(0)
          return {
            size: buf.byteLength,
            slice: (start?: number, end?: number) => ({
              arrayBuffer: async () => buf.slice(start, end),
            }),
            arrayBuffer: async () => buf.slice(0),
          }
        },
        createWritable: async () => {
          let nextBuf = new ArrayBuffer(0)
          return {
            write: async (data: ArrayBuffer) => {
              nextBuf = data.slice(0)
            },
            close: async () => {
              files.set(name, nextBuf)
            },
          }
        },
      }
    }),
    removeEntry: vi.fn(async (name: string) => {
      files.delete(name)
    }),
    values: async function* () {
      for (const name of files.keys()) {
        yield { kind: 'file', name }
      }
    },
  }
  return { files, dirHandle }
}

describe('WaveformCache & WaveformOPFSStorage', () => {
  beforeEach(() => {
    waveformCache.dispose()
    const storageAny = waveformOPFSStorage as unknown as {
      rootHandle: unknown
      dirHandle: unknown
      initPromise: Promise<unknown> | null
    }
    storageAny.rootHandle = null
    storageAny.dirHandle = null
    storageAny.initPromise = null
    waveformCache.setMediaPathResolver(() => '/media/long.mp4')
  })

  afterEach(() => {
    waveformCache.dispose()
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
  })

  it('saveRange does not double-offset slices when startTime > 0 and getCachedRange guards bounds', async () => {
    const { dirHandle } = createFakeOpfsDir()
    vi.stubGlobal('navigator', {
      storage: { getDirectory: vi.fn(async () => dirHandle) },
    })

    // 10s range starting at 60s @ 25Hz = 250 samples starting at index 0.
    const rangePeaks = new Float32Array(250)
    for (let i = 0; i < rangePeaks.length; i++) {
      rangePeaks[i] = (i + 1) / 250
    }

    await waveformOPFSStorage.saveRange('m-range', {
      duration: 69.5, // slightly shorter than 70s to verify bounds expansion in getCachedRange
      channels: 1,
      sampleRate: 25,
      startTime: 60,
      endTime: 70,
      peaks: rangePeaks,
    })

    const loaded = await waveformOPFSStorage.getCachedRange('m-range', 25, 60, 70)
    expect(loaded).not.toBeNull()
    expect(loaded!.startSample).toBe(60 * 25)
    expect(loaded!.peaks[60 * 25]).toBeCloseTo(1 / 250, 5)
    expect(loaded!.peaks[60 * 25 + 249]).toBeCloseTo(1, 5)
  })

  it('waveformOPFSStorage.save writes subarray views using byteOffset and byteLength', async () => {
    const { dirHandle } = createFakeOpfsDir()
    vi.stubGlobal('navigator', {
      storage: { getDirectory: vi.fn(async () => dirHandle) },
    })

    const backing = new Float32Array([99, 99, 0.25, 0.5, 0.75, 1.0, 88, 88])
    const sub = backing.subarray(2, 6)

    await waveformOPFSStorage.save('m-sub', {
      duration: 0.4,
      channels: 1,
      levels: [{ sampleRate: 10, peaks: sub }],
    })

    const level = await waveformOPFSStorage.getLevel('m-sub', 0)
    expect(level).not.toBeNull()
    expect(Array.from(level!.peaks)).toEqual([0.25, 0.5, 0.75, 1.0])
  })

  it('prepareVisibleWaveformRange caches full decoded peaks so scroll does not re-decode and routes through generationQueue', async () => {
    const { dirHandle } = createFakeOpfsDir()
    vi.stubGlobal('navigator', {
      storage: { getDirectory: vi.fn(async () => dirHandle) },
    })

    const extractWaveform = vi.fn(async (_path: string, sps = 25) => ({
      peaks: new Float32Array(Math.round(600 * sps)).fill(0.5),
      duration: 600,
      samplesPerSecond: sps,
    }))
    vi.stubGlobal('window', {
      editorHost: { media: { extractWaveform } },
    })

    const first = await waveformCache.prepareVisibleWaveformRange('long-1', 'blob:long', 10, 30, 60)
    expect(first).not.toBeNull()
    expect(extractWaveform).toHaveBeenCalledTimes(1)

    // Scrolling to 200..220s at the same resolution hits cache without re-decoding.
    const second = await waveformCache.prepareVisibleWaveformRange('long-1', 'blob:long', 200, 220, 60)
    expect(second).not.toBeNull()
    expect(extractWaveform).toHaveBeenCalledTimes(1)
  })

  it('clearMedia aborts in-flight native extractWaveform and drops late completion via generation token', async () => {
    const { dirHandle } = createFakeOpfsDir()
    vi.stubGlobal('navigator', {
      storage: { getDirectory: vi.fn(async () => dirHandle) },
    })

    let resolveNative!: (val: { peaks: Float32Array; duration: number; samplesPerSecond: number }) => void
    const extractWaveform = vi.fn(
      () =>
        new Promise<{ peaks: Float32Array; duration: number; samplesPerSecond: number }>((resolve) => {
          resolveNative = resolve
        }),
    )
    vi.stubGlobal('window', {
      editorHost: { media: { extractWaveform } },
    })

    const pending = waveformCache.getWaveform('m-clear', 'blob:clear')
    await vi.waitFor(() => {
      expect(extractWaveform).toHaveBeenCalledTimes(1)
    })

    await waveformCache.clearMedia('m-clear')
    await expect(pending).rejects.toThrow('Aborted')

    resolveNative({
      peaks: new Float32Array([0.1, 0.2, 0.3]),
      duration: 1,
      samplesPerSecond: 500,
    })
    await Promise.resolve()
    await Promise.resolve()

    expect(waveformCache.getFromMemoryCacheSync('m-clear')).toBeNull()
    expect(await waveformOPFSStorage.exists('m-clear')).toBe(false)
  })

  it('refcounts active consumers so releasing one split clip does not abort a visible sibling', async () => {
    const { dirHandle } = createFakeOpfsDir()
    vi.stubGlobal('navigator', {
      storage: { getDirectory: vi.fn(async () => dirHandle) },
    })

    let resolveNative!: (val: { peaks: Float32Array; duration: number; samplesPerSecond: number }) => void
    const extractWaveform = vi.fn(
      () =>
        new Promise<{ peaks: Float32Array; duration: number; samplesPerSecond: number }>((resolve) => {
          resolveNative = resolve
        }),
    )
    vi.stubGlobal('window', {
      editorHost: { media: { extractWaveform } },
    })

    const releaseA = waveformCache.acquireConsumer('split-wf')
    const releaseB = waveformCache.acquireConsumer('split-wf')

    const promise = waveformCache.getWaveform('split-wf', 'blob:split')
    await vi.waitFor(() => {
      expect(extractWaveform).toHaveBeenCalledTimes(1)
    })
    expect(waveformCache.hasPendingGeneration('split-wf')).toBe(true)

    releaseA()
    expect(waveformCache.hasPendingGeneration('split-wf')).toBe(true)

    resolveNative({
      peaks: new Float32Array([0.4, 0.8]),
      duration: 0.004,
      samplesPerSecond: 500,
    })
    const wf = await promise
    expect(wf.isComplete).toBe(true)

    releaseB()
  })

  it('waveformOPFSStorage resets rejected initPromise so transient OPFS errors recover', async () => {
    const { dirHandle } = createFakeOpfsDir()
    let calls = 0
    vi.stubGlobal('navigator', {
      storage: {
        getDirectory: vi.fn(async () => {
          calls += 1
          if (calls === 1) {
            throw new Error('temporary OPFS error')
          }
          return dirHandle
        }),
      },
    })

    await expect(waveformOPFSStorage.exists('recover-id')).resolves.toBe(false)
    await waveformOPFSStorage.save('recover-id', {
      duration: 0.2,
      channels: 1,
      levels: [{ sampleRate: 10, peaks: new Float32Array([0.5, 0.5]) }],
    })
    await expect(waveformOPFSStorage.exists('recover-id')).resolves.toBe(true)
    expect(calls).toBe(2)
  })
})
