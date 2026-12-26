import { afterEach, describe, expect, it, vi } from 'vitest'
import { mockModelCaches } from '@/shared/utils/test-model-cache-utils'
import {
  clearLocalModelCache,
  inspectAllLocalModelCaches,
  TRANSFORMERS_CACHE_NAME,
} from '@/shared/utils/local-model-cache'
import { ONNX_MODEL_CACHE_NAME } from '@/shared/utils/onnx-model-cache'

vi.mock('onnxruntime-web', () => ({ env: { wasm: {} } }))
vi.mock('@/shared/state/local-inference', () => ({
  useLocalInferenceStore: { getState: () => ({ runtimesById: {} }) },
  localInferenceRuntimeRegistry: { registerRuntime: vi.fn(), unregisterRuntime: vi.fn() },
}))
vi.mock('@/shared/utils/ort-runtime', () => ({
  ORT_WASM_PATHS: { mjs: '', wasm: '' },
}))

import { supertonicTtsService } from './supertonic-tts-service'

const SUPERTONIC_ONNX_BASE_URL =
  'https://huggingface.co/spaces/Supertone/supertonic-3/resolve/main/assets/onnx'
const SUPERTONIC_VOICE_STYLE_URL =
  'https://huggingface.co/spaces/Supertone/supertonic-3/resolve/main/assets/voice_styles/F1.json'
const RIFE_MODEL_URL =
  'https://huggingface.co/walterlow/RIFE_fp32_timestep/resolve/main/RIFE_fp32_timestep.onnx'
const WRONG_ORIGIN = SUPERTONIC_VOICE_STYLE_URL.replace('huggingface.co', 'example.com')
const QUERY_SUPERTONIC_DECOY_URL =
  'https://example.com/other/model.onnx?ref=/supertonic-3/resolve/main/assets/onnx/tts.json'

const SUPERTONIC_CORE_FILES = [
  'duration_predictor.onnx',
  'text_encoder.onnx',
  'vector_estimator.onnx',
  'vocoder.onnx',
  'tts.json',
  'unicode_indexer.json',
] as const

const SUPERTONIC_CORE_URLS = SUPERTONIC_CORE_FILES.map(
  (file) => `${SUPERTONIC_ONNX_BASE_URL}/${file}`,
)

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('supertonicTtsService.isModelCached', () => {
  it('returns true when all six core URLs exist under the real Supertonic ONNX base', async () => {
    mockModelCaches({
      [ONNX_MODEL_CACHE_NAME]: [...SUPERTONIC_CORE_URLS, SUPERTONIC_VOICE_STYLE_URL, RIFE_MODEL_URL],
    })

    await expect(supertonicTtsService.isModelCached()).resolves.toBe(true)
  })

  it('returns false when any one of the six core files is missing', async () => {
    for (const missingUrl of SUPERTONIC_CORE_URLS) {
      mockModelCaches({
        [ONNX_MODEL_CACHE_NAME]: SUPERTONIC_CORE_URLS.filter((url) => url !== missingUrl),
      })

      await expect(supertonicTtsService.isModelCached()).resolves.toBe(false)
    }
  })

  it('returns false when the six core URLs live only in another cache bucket', async () => {
    mockModelCaches({
      [TRANSFORMERS_CACHE_NAME]: SUPERTONIC_CORE_URLS,
    })

    await expect(supertonicTtsService.isModelCached()).resolves.toBe(false)
  })

  it('rejects unrelated suffix, model, subdir, casing, and query-string URL decoys', async () => {
    const decoyCases: Array<readonly string[]> = [
      // Matching basenames on an unrelated origin
      SUPERTONIC_CORE_FILES.map((file) => `https://example.com/other/onnx/${file}`),
      // Matching basenames on a different Hugging Face model
      SUPERTONIC_CORE_FILES.map(
        (file) => `https://huggingface.co/other-org/other-tts/resolve/main/assets/onnx/${file}`,
      ),
      // Five real files plus sixth placed in the wrong subdirectory under supertonic-3
      [
        ...SUPERTONIC_CORE_URLS.slice(0, 5),
        'https://huggingface.co/spaces/Supertone/supertonic-3/resolve/main/assets/voice_styles/unicode_indexer.json',
      ],
      // Five real files plus sixth carrying a query string that would miss cache.match
      [...SUPERTONIC_CORE_URLS.slice(0, 5), `${SUPERTONIC_ONNX_BASE_URL}/unicode_indexer.json?v=1`],
      // Five real files plus sixth with mismatched path casing that would miss cache.match
      [
        ...SUPERTONIC_CORE_URLS.slice(0, 5),
        'https://huggingface.co/spaces/supertone/supertonic-3/resolve/main/assets/onnx/unicode_indexer.json',
      ],
    ]

    for (const urls of decoyCases) {
      mockModelCaches({
        [ONNX_MODEL_CACHE_NAME]: urls,
      })

      await expect(supertonicTtsService.isModelCached()).resolves.toBe(false)
    }
  })

  it.each([true, false])('on cancellation keeps only a complete model (complete=%s)', async (complete) => {
    const core = complete ? SUPERTONIC_CORE_URLS : SUPERTONIC_CORE_URLS.slice(1)
    const unrelated = [RIFE_MODEL_URL, WRONG_ORIGIN, 'https://example.com/duration_predictor.onnx']
    const mock = mockModelCaches({ [ONNX_MODEL_CACHE_NAME]: [...core, ...unrelated] })
    const controller = new AbortController()
    const fetch = vi.fn(() => { throw new Error('Unexpected request') })
    vi.stubGlobal('fetch', fetch)
    vi.stubGlobal('window', {})

    await expect(supertonicTtsService.generateSpeechFile({
      text: 'Test',
      voice: 'F1',
      language: 'en',
      speed: 1,
      signal: controller.signal,
      onProgress: () => controller.abort(),
    })).rejects.toMatchObject({ name: 'AbortError' })

    expect(controller.signal.aborted).toBe(true)
    expect(fetch).not.toHaveBeenCalled()
    expect(mock.listUrls(ONNX_MODEL_CACHE_NAME)).toEqual(
      complete ? [...core, ...unrelated] : unrelated,
    )
  })

  it('reports false after user-requested removal while keeping unrelated entries intact', async () => {
    const mock = mockModelCaches({
      [ONNX_MODEL_CACHE_NAME]: [
        ...SUPERTONIC_CORE_URLS,
        SUPERTONIC_VOICE_STYLE_URL,
        RIFE_MODEL_URL,
        WRONG_ORIGIN,
        QUERY_SUPERTONIC_DECOY_URL,
      ],
    })

    await expect(supertonicTtsService.isModelCached()).resolves.toBe(true)

    const supertonic = (await inspectAllLocalModelCaches()).find(
      (entry) => entry.id === 'supertonic-tts',
    )
    expect(supertonic).toBeDefined()
    if (!supertonic) throw new Error('Expected supertonic-tts cache summary')
    expect(await clearLocalModelCache(supertonic)).toBe(true)

    await expect(supertonicTtsService.isModelCached()).resolves.toBe(false)
    expect(mock.listUrls(ONNX_MODEL_CACHE_NAME)).toEqual([
      RIFE_MODEL_URL,
      WRONG_ORIGIN,
      QUERY_SUPERTONIC_DECOY_URL,
    ])
  })
})
