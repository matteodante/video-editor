import { afterEach, describe, expect, it, vi } from 'vitest'
import { machineKey, probeEngineLanes } from '@/_legacy/side-work/engine-probe'

// The side-work scheduler the filmstrip cache sizes its extractions by starts this probe at a project's first open.
describe('probeEngineLanes', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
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
    stored.set(`droneclean.side-work.engine-lanes.v2:${key}`, JSON.stringify({ transcode: 3, framesPerSecond: [100, 190, 260] }))

    await expect(probeEngineLanes()).resolves.toMatchObject({ transcode: 3, source: 'cached' })
    expect(getContext).not.toHaveBeenCalled()
  })
})
