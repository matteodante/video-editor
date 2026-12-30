import { afterEach, describe, expect, it, vi } from 'vitest'
import { machineKey, probeEngineLanes } from '@/infrastructure/side-work/engine-probe'

describe('probeEngineLanes', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('preserves queued deltas under load and stops decoding as soon as the codec fails', async () => {
    const closeEncoder = vi.fn()
    const decoded: number[] = []
    const failure = new DOMException('hardware decode failed', 'EncodingError')
    let failDecoder: () => void
    vi.stubGlobal('OffscreenCanvas', class {
      getContext() {
        return { createLinearGradient: () => ({ addColorStop() {} }), fillRect() {} }
      }
    })
    vi.stubGlobal('VideoFrame', class { close() {} })
    vi.stubGlobal('EncodedVideoChunk', class {
      byteLength = 1
      readonly timestamp: number
      constructor(init: EncodedVideoChunkInit) { this.timestamp = init.timestamp }
      copyTo() {}
    })
    vi.stubGlobal('VideoDecoder', class {
      state = 'configured'
      decodeQueueSize = 0
      decode(chunk: EncodedVideoChunk) {
        decoded.push(chunk.timestamp)
        this.decodeQueueSize = 20
      }
      configure() {}
      constructor(init: VideoDecoderInit) {
        failDecoder = () => {
          this.state = 'closed'
          this.decodeQueueSize = 0
          init.error(failure)
        }
      }
    })
    vi.stubGlobal('VideoEncoder', class {
      static async isConfigSupported() { return { supported: true } }
      encodeQueueSize = 0
      close = closeEncoder
      configure() {}
      constructor(private readonly init: VideoEncoderInit) {}
      encode() {
        this.encodeQueueSize++
        if (this.encodeQueueSize !== 1) return
        queueMicrotask(() => {
          const emit = (timestamp: number) => this.init.output(new EncodedVideoChunk({
            type: timestamp === 0 ? 'key' : 'delta', timestamp, data: new Uint8Array(1),
          }))
          emit(0)
          emit(1)
          failDecoder()
          emit(2)
        })
      }
    })

    await expect(probeEngineLanes({ force: true })).resolves.toMatchObject({
      source: 'fallback', transcode: 1, reason: failure.message,
    })
    expect(decoded).toEqual([0, 1])
    expect(closeEncoder).toHaveBeenCalledOnce()
  })

  it('reads the cached width under a key naming the WebGPU adapter, and makes no WebGL context', async () => {
    const getContext = vi.fn(() => null)
    vi.stubGlobal(
      'OffscreenCanvas',
      class {
        getContext = getContext
      },
    )
    vi.stubGlobal('VideoEncoder', class {})
    vi.stubGlobal('VideoDecoder', class {})
    const stored = new Map<string, string>()
    vi.stubGlobal('localStorage', {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => stored.set(key, value),
    })
    vi.stubGlobal('navigator', {
      platform: 'Win32',
      hardwareConcurrency: 16,
      deviceMemory: 8,
      userAgent: 'Mozilla/5.0 Chrome/142.0.0.0 Electron/39.2.0',
      gpu: { requestAdapter: async () => ({ info: { vendor: 'nvidia', architecture: 'blackwell', device: '', description: '' } }) },
    })
    const key = machineKey({ platform: 'Win32', cores: 16, memoryGb: 8, gpu: 'nvidia blackwell', browser: 'Chrome/142.0.0.0' })
    stored.set(`video-editor.side-work.engine-lanes.v2:${key}`, JSON.stringify({ transcode: 3, framesPerSecond: [100, 190, 260] }))

    await expect(probeEngineLanes()).resolves.toMatchObject({ transcode: 3, source: 'cached' })
    expect(getContext).not.toHaveBeenCalled()
  })
})
