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
  getOrt: async () => ({}),
  ORT_WASM_PATHS: { mjs: '/ort.mjs', wasm: '/ort.wasm' },
  TRANSFORMERS_WASM_PATHS: { mjs: '/ort.mjs', wasm: '/ort.wasm' },
}))
vi.mock('onnxruntime-web', () => ({
  env: { wasm: {} },
  InferenceSession: { create: vi.fn(async () => { throw new Error('stop') }) },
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
  it('uses Loading instead of Downloading progress wording when offlineOnly is true', async () => {
    host(true)
    vi.stubGlobal('navigator', { gpu: {}, userAgent: '' })
    const stages: string[] = []
    const supertonicNetwork = vi.fn(async (input: string | URL) => {
      const url = String(input)
      if (url.endsWith('.json')) return new Response('{}', { status: 200 })
      return new Response(new Uint8Array([1, 2, 3, 4]), {
        status: 200,
        headers: { 'Content-Length': '4' },
      })
    })
    vi.stubGlobal('fetch', supertonicNetwork)
    await expect(supertonicTtsService.generateSpeechFile({
      text: 'hello', voice: 'M3', language: 'en', speed: 1,
      onProgress: (stage) => stages.push(stage),
    })).rejects.toThrow('stop')
    expect(stages.some((s) => s.startsWith('Loading Supertonic models ('))).toBe(true)
    expect(stages.some((s) => s.includes('Downloading'))).toBe(false)

    const musicStages: string[] = []
    const { AutoTokenizer, MusicgenForConditionalGeneration } = await import('@huggingface/transformers')
    vi.spyOn(AutoTokenizer, 'from_pretrained').mockResolvedValue((() => ({})) as never)
    vi.spyOn(MusicgenForConditionalGeneration, 'from_pretrained').mockImplementation(
      (async (_id: string, opts?: { progress_callback?: (info: Record<string, unknown>) => void }) => {
        opts?.progress_callback?.({ status: 'progress', file: 'model.onnx', loaded: 5, total: 10 })
        throw new Error('stop')
      }) as never,
    )
    await expect(musicgenService.generateMusicFile({
      prompt: 'calm', durationSeconds: 2,
      onProgress: (stage) => musicStages.push(stage),
    })).rejects.toThrow('stop')
    expect(musicStages.some((s) => s.startsWith('Loading ') && s.includes('(50%)'))).toBe(true)
    expect(musicStages.some((s) => s.includes('Downloading'))).toBe(false)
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

  it('continues serving only local files with zero Range headers after 200 hits for config.json and tokenizer_config.json', async () => {
    const repo = 'Xenova/all-MiniLM-L6-v2'
    const prefix = `/__local_models/${repo}/`
    host(true)
    const options = modelWorkerOptions()
    vi.stubGlobal('window', undefined)
    const postMessage = vi.fn()
    const addEventListener = vi.fn()
    vi.stubGlobal('self', { ...options, postMessage, addEventListener })
    const hits: string[] = []
    const network = vi.fn(async (input: string | URL, init?: RequestInit) => {
      const url = String(input)
      if (!url.startsWith(prefix) || new Headers(init?.headers).has('Range')) {
        throw new Error('external request or range probe')
      }
      const rel = url.slice(prefix.length)
      if (rel === 'config.json') {
        hits.push(rel)
        return new Response(JSON.stringify({ model_type: 'bert', architectures: ['BertModel'] }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      }
      if (rel === 'tokenizer_config.json') {
        hits.push(rel)
        return new Response(JSON.stringify({ tokenizer_class: 'BertTokenizer' }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      }
      return new Response(null, { status: 404 })
    })
    vi.stubGlobal('fetch', network)
    vi.resetModules()
    const { env } = await import('@huggingface/transformers')
    const original = { useFS: env.useFS, useFSCache: env.useFSCache, fetch: env.fetch,
      allowRemoteModels: env.allowRemoteModels, allowLocalModels: env.allowLocalModels,
      localModelPath: env.localModelPath, useBrowserCache: env.useBrowserCache }
    try {
      Object.assign(env, { useFS: false, useFSCache: false, fetch: network })
      await import('@/infrastructure/analysis/embeddings/embeddings-worker')
      addEventListener.mock.calls[0]![1]({ data: { type: 'init' } })
      await vi.waitFor(() => expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'error' })))
      expect(hits).toEqual(expect.arrayContaining(['config.json', 'tokenizer_config.json']))
      expect(network.mock.calls.length).toBeGreaterThan(2)
      for (const [url, init] of network.mock.calls) {
        expect(String(url).startsWith(prefix)).toBe(true)
        expect(new Headers(init?.headers).has('Range')).toBe(false)
      }
    } finally {
      Object.assign(env, original)
    }
  })
})
