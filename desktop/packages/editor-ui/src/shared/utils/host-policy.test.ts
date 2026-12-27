import { afterEach, describe, expect, it, vi } from 'vitest'
import { configureTransformers, featureEnabled, modelWorkerOptions } from './host-policy'
import { getStoredTtsEngine, hasTtsEngine } from './tts-settings'
import { fetchOnnxModelBytes, RIFE_MODEL_URL } from './onnx-model-cache'
import { RifeInterpolator } from '@/infrastructure/interpolation/rife-interpolator'
import { fetchLottieAnimations } from '@/features/lottie-browser/services/lottiefiles-api'
import { kokoroTtsService } from '@/features/editor/services/kokoro-tts-service'
import { mossTtsService } from '@/features/editor/services/moss-tts-service'
import { supertonicTtsService } from '@/features/editor/services/supertonic-tts-service'
import { musicgenService } from '@/features/editor/services/musicgen-service'
import { scoreFillerRangesWithClap } from '@/features/timeline/utils/filler-audio-confidence'

vi.mock('@/shared/utils/ort-runtime', () => ({
  getOrt: async () => ({}), TRANSFORMERS_WASM_PATHS: { mjs: '/ort.mjs', wasm: '/ort.wasm' },
}))
vi.mock('@/features/timeline/deps/composition-runtime', () => ({}))
vi.mock('@/features/timeline/deps/media-library-resolver', () => ({}))

const optional = ['clap', 'musicgen', 'moss-tts', 'kokoro-tts', 'supertonic-tts']
function host(offlineOnly: boolean, disabledOptionalFeatures: string[] = []) {
  vi.stubGlobal('window', { editorHost: { networkPolicy: { offlineOnly, disabledOptionalFeatures } } })
}

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

describe('host network policy', () => {
  it('preserves standalone remote RIFE and Transformers defaults', async () => {
    const env = { useBrowserCache: false, allowRemoteModels: true, allowLocalModels: false, localModelPath: '/models/' }
    configureTransformers(env)
    expect(env).toEqual({ useBrowserCache: true, allowRemoteModels: true, allowLocalModels: false, localModelPath: '/models/' })
    expect(modelWorkerOptions()).toBeUndefined()
    expect(getStoredTtsEngine()).toBe('kokoro')
    expect(featureEnabled('lottie-online')).toBe(true)
    const network = vi.fn(async () => new Response('weights'))
    vi.stubGlobal('fetch', network)
    await fetchOnnxModelBytes(RIFE_MODEL_URL)
    expect(network).toHaveBeenCalledWith(RIFE_MODEL_URL, undefined)
  })

  it('uses the verified same-origin RIFE route in its worker and never retries a cache miss remotely', async () => {
    host(true)
    const options = modelWorkerOptions()
    vi.stubGlobal('window', undefined)
    vi.stubGlobal('self', options)
    const network = vi.fn(async (url: string) => {
      if (!url.startsWith('/__local_models/')) throw new Error('external request')
      return new Response('weights')
    })
    vi.stubGlobal('fetch', network)
    await new RifeInterpolator().ready()
    network.mockResolvedValueOnce(new Response(null, { status: 404 }))
    await expect(new RifeInterpolator().ready()).rejects.toThrow('404')
    expect(network.mock.calls.map(([url]) => url)).toEqual(
      Array(2).fill('/__local_models/walterlow/RIFE_fp32_timestep/RIFE_fp32_timestep.onnx'),
    )
  })

  it.each([true, false])('blocks disabled services before initialization, offline=%s', async (offline) => {
    host(offline, [...optional, 'lottie-online', 'url-media-import'])
    const network = vi.fn(async () => { throw new Error('external request') })
    vi.stubGlobal('fetch', network)
    vi.stubGlobal('navigator', { gpu: {}, storage: { getDirectory: vi.fn() } })
    vi.stubGlobal('document', {})
    vi.stubGlobal('Worker', vi.fn())
    expect(hasTtsEngine()).toBe(false)
    expect(featureEnabled('url-media-import')).toBe(false)
    const speech = { text: 'test', speed: 1 }
    await expect(kokoroTtsService.generateSpeechFile({ ...speech, voice: 'af_heart', model: 'fp32' })).rejects.toThrow()
    await expect(mossTtsService.generateSpeechFile({ ...speech, voice: 'Xiaoyu' })).rejects.toThrow()
    await expect(supertonicTtsService.generateSpeechFile({ ...speech, voice: 'M3', language: 'auto' })).rejects.toThrow()
    await expect(musicgenService.generateMusicFile({ prompt: 'test', durationSeconds: 2 })).rejects.toThrow()
    await expect(scoreFillerRangesWithClap({})).rejects.toThrow('clap')
    await expect(fetchLottieAnimations({ category: 'popular' })).rejects.toThrow('lottie-online')
    expect(network).not.toHaveBeenCalled()
    expect(Worker).not.toHaveBeenCalled()
  })

  it('ignores a persisted engine when the host disables it', () => {
    host(false, ['kokoro-tts', 'moss-tts'])
    vi.stubGlobal('localStorage', { getItem: () => 'kokoro' })
    expect(getStoredTtsEngine()).toBe('supertonic')
  })
})

describe('offline Transformers workers', () => {
  it.each([
    ['Xenova/clip-vit-base-patch32', () => import('@/infrastructure/analysis/embeddings/clip-worker')],
    ['Xenova/all-MiniLM-L6-v2', () => import('@/infrastructure/analysis/embeddings/embeddings-worker')],
    ['LiquidAI/LFM2.5-VL-450M-ONNX', () => import('@/infrastructure/analysis/lfm-scene-worker')],
  ] as const)('uses only local files for %s even on a metadata miss', async (repo, load) => {
    host(true)
    const options = modelWorkerOptions()
    vi.stubGlobal('window', undefined)
    const postMessage = vi.fn()
    const addEventListener = vi.fn()
    vi.stubGlobal('self', { ...options, postMessage, addEventListener })
    const network = vi.fn(async (input: string | URL, init?: RequestInit) => {
      if (!String(input).startsWith('/__local_models/') || new Headers(init?.headers).has('Range')) {
        throw new Error('external request or range probe')
      }
      return new Response(null, { status: 404 })
    })
    vi.stubGlobal('fetch', network)
    const { env } = await import('@huggingface/transformers')
    const original = { useFS: env.useFS, useFSCache: env.useFSCache, fetch: env.fetch,
      allowRemoteModels: env.allowRemoteModels, allowLocalModels: env.allowLocalModels,
      localModelPath: env.localModelPath, useBrowserCache: env.useBrowserCache }
    try {
      Object.assign(env, { useFS: false, useFSCache: false, fetch: network })
      await load()
      expect(env).toMatchObject({ allowRemoteModels: false, allowLocalModels: true, useBrowserCache: false })
      addEventListener.mock.calls[0]![1]({ data: { type: 'init' } })
      await vi.waitFor(() => expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'error' })))
      expect(network.mock.calls.length).toBeGreaterThan(0)
      for (const [url, init] of network.mock.calls) {
        expect(String(url).startsWith('/__local_models/' + repo + '/')).toBe(true)
        expect(new Headers(init?.headers).has('Range')).toBe(false)
      }
    } finally {
      Object.assign(env, original)
    }
  })
})
