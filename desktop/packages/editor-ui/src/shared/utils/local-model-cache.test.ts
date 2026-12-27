import { afterEach, describe, expect, it, vi } from 'vitest'
import { mockModelCaches } from '@/shared/utils/test-model-cache-utils'
import {
  clearLocalModelCache,
  deleteCachedModelEntries,
  hasCachedModelEntries,
  inspectAllLocalModelCaches,
  TRANSFORMERS_CACHE_NAME,
} from './local-model-cache'
import { ONNX_MODEL_CACHE_NAME } from './onnx-model-cache'

const RIFE_MODEL_URL =
  'https://huggingface.co/walterlow/RIFE_fp32_timestep/resolve/main/RIFE_fp32_timestep.onnx'
const RIFE_LOOKALIKES = [
  RIFE_MODEL_URL.replace('huggingface.co', 'example.com'),
  RIFE_MODEL_URL.replace('RIFE_fp32_timestep.onnx', 'other.onnx'),
  `${RIFE_MODEL_URL}?variant=other`,
]
const OTHER_ORG_RIFE_DECOY_URL =
  'https://huggingface.co/other-org/RIFE_fp32_timestep/resolve/main/RIFE_fp32_timestep.onnx'
const QUERY_RIFE_DECOY_URL =
  'https://huggingface.co/other/model/resolve/main/model.onnx?redirect=/walterlow/RIFE_fp32_timestep/resolve/main/RIFE_fp32_timestep.onnx'
const HASH_RIFE_DECOY_URL =
  'https://huggingface.co/other/model/resolve/main/model.onnx#/walterlow/RIFE_fp32_timestep/'
const SUPERTONIC_MODEL_URL =
  'https://huggingface.co/spaces/Supertone/supertonic-3/resolve/main/assets/onnx/vocoder.onnx'
const QUERY_SUPERTONIC_DECOY_URL =
  'https://example.com/other/model.onnx?source=/supertonic-3/resolve/main/assets/onnx/vocoder.onnx'

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('local-model-cache RIFE inspection and removal', () => {
  it('inspects the real RIFE ONNX URL while ignoring decoys, and removes only RIFE on clear', async () => {
    const mock = mockModelCaches({
      [ONNX_MODEL_CACHE_NAME]: [
        { url: RIFE_MODEL_URL, contentLength: 4096 },
        ...RIFE_LOOKALIKES,
        { url: OTHER_ORG_RIFE_DECOY_URL, contentLength: 2048 },
        { url: QUERY_RIFE_DECOY_URL, contentLength: 1024 },
        { url: HASH_RIFE_DECOY_URL, contentLength: 512 },
        { url: SUPERTONIC_MODEL_URL, contentLength: 8192 },
      ],
      [TRANSFORMERS_CACHE_NAME]: [{ url: RIFE_MODEL_URL, contentLength: 4096 }],
    })

    const summaries = await inspectAllLocalModelCaches()
    const rife = summaries.find((entry) => entry.id === 'rife')
    expect(rife).toBeDefined()
    if (!rife) throw new Error('Expected rife cache summary')
    expect(rife).toMatchObject({
      exists: true,
      downloaded: true,
      entryCount: 1,
      totalBytes: 4096,
      sizeStatus: 'exact',
      inspectionState: 'ready',
    })

    const removed = await clearLocalModelCache(rife)
    expect(removed).toBe(true)

    expect(mock.listUrls(ONNX_MODEL_CACHE_NAME)).toEqual([
      ...RIFE_LOOKALIKES,
      OTHER_ORG_RIFE_DECOY_URL,
      QUERY_RIFE_DECOY_URL,
      HASH_RIFE_DECOY_URL,
      SUPERTONIC_MODEL_URL,
    ])
    expect(mock.listUrls(TRANSFORMERS_CACHE_NAME)).toEqual([RIFE_MODEL_URL])

    const afterClear = (await inspectAllLocalModelCaches()).find((entry) => entry.id === 'rife')
    expect(afterClear).toMatchObject({
      exists: false,
      downloaded: false,
      entryCount: 0,
      totalBytes: 0,
    })
  })

  it('reports RIFE missing when only decoys or other buckets contain entries', async () => {
    const mock = mockModelCaches({
      [ONNX_MODEL_CACHE_NAME]: [
        ...RIFE_LOOKALIKES,
        OTHER_ORG_RIFE_DECOY_URL,
        QUERY_RIFE_DECOY_URL,
        HASH_RIFE_DECOY_URL,
        SUPERTONIC_MODEL_URL,
      ],
      [TRANSFORMERS_CACHE_NAME]: [RIFE_MODEL_URL],
    })

    const rife = (await inspectAllLocalModelCaches()).find((entry) => entry.id === 'rife')
    expect(rife).toBeDefined()
    if (!rife) throw new Error('Expected rife cache summary')
    expect(rife).toMatchObject({
      exists: false,
      downloaded: false,
      entryCount: 0,
    })

    expect(await clearLocalModelCache(rife)).toBe(false)
    expect(mock.listUrls(ONNX_MODEL_CACHE_NAME)).toEqual([
      ...RIFE_LOOKALIKES,
      OTHER_ORG_RIFE_DECOY_URL,
      QUERY_RIFE_DECOY_URL,
      HASH_RIFE_DECOY_URL,
      SUPERTONIC_MODEL_URL,
    ])
    expect(mock.listUrls(TRANSFORMERS_CACHE_NAME)).toEqual([RIFE_MODEL_URL])
  })

  it('normalizes mixed-case fragments and ignores query/hash strings in entry helpers', async () => {
    const mock = mockModelCaches({
      [ONNX_MODEL_CACHE_NAME]: [
        RIFE_MODEL_URL,
        QUERY_RIFE_DECOY_URL,
        HASH_RIFE_DECOY_URL,
        QUERY_SUPERTONIC_DECOY_URL,
      ],
    })

    expect(
      await hasCachedModelEntries(ONNX_MODEL_CACHE_NAME, ['/walterlow/RIFE_fp32_timestep/']),
    ).toBe(true)
    expect(await hasCachedModelEntries(ONNX_MODEL_CACHE_NAME, ['/supertonic-3/'])).toBe(false)

    const deletedRife = await deleteCachedModelEntries(ONNX_MODEL_CACHE_NAME, [
      '/walterlow/RIFE_fp32_timestep/',
    ])
    expect(deletedRife).toBe(1)
    expect(
      await hasCachedModelEntries(ONNX_MODEL_CACHE_NAME, ['/walterlow/RIFE_fp32_timestep/']),
    ).toBe(false)

    const deletedSupertonic = await deleteCachedModelEntries(ONNX_MODEL_CACHE_NAME, [
      '/supertonic-3/',
    ])
    expect(deletedSupertonic).toBe(0)
    expect(mock.listUrls(ONNX_MODEL_CACHE_NAME)).toEqual([
      QUERY_RIFE_DECOY_URL,
      HASH_RIFE_DECOY_URL,
      QUERY_SUPERTONIC_DECOY_URL,
    ])
  })
})

describe('optional models', () => {
  const cases = [
    ['whisper', 'onnx-community/Whisper-tiny'],
    ['gemma', 'onnx-community/Gemma-4-E4B-it-ONNX'],
    ['clip', 'Xenova/CLIP-vit-base-patch32'],
    ['minilm', 'Xenova/all-MiniLM-L6-v2'],
    ['lfm', 'LiquidAI/LFM2.5-VL-450M-ONNX'],
    ['clap', 'Xenova/clap-htsat-unfused'],
    ['kokoro-tts', 'onnx-community/Kokoro-82M-v1.0-ONNX'],
    ['kokoro-voices', 'onnx-community/Kokoro-82M-v1.0-ONNX'],
    ['musicgen-small', 'Xenova/musicgen-small'],
    ['parakeet', 'onnx-community/parakeet-tdt-0.6b-v3-optimized-onnx'],
  ] as const

  it.each(cases)('scopes %s inspection and removal to its own origin and repo', async (id, repo) => {
    const bucket = id === 'kokoro-voices' ? id : id === 'parakeet' ? ONNX_MODEL_CACHE_NAME : TRANSFORMERS_CACHE_NAME
    const name = id === 'kokoro-voices' ? 'voices/af_heart.bin' : 'onnx/model.onnx'
    const url = 'https://huggingface.co/' + repo + '/resolve/main/' + name
    const decoys = [
      url.replace('huggingface.co', 'huggingface.co.example.org'),
      url.replace('https:', 'http:'),
      url.replace(repo, 'other/repo/resolve/main/' + repo),
      'https://huggingface.co/unrelated/item?url=' + url,
    ]
    const cache = mockModelCaches({ [bucket]: [{ url, contentLength: 21 }, ...decoys] })
    const summary = (await inspectAllLocalModelCaches()).find((item) => item.id === id)!
    expect(summary).toMatchObject({ entryCount: 1, totalBytes: 21 })
    expect(await clearLocalModelCache(summary)).toBe(true)
    expect(cache.listUrls(bucket)).toEqual(decoys)
  })

  it('counts nested MOSS files and clears only its own directory without creating anything', async () => {
    const removeEntry = vi.fn()
    const files = { async *values() { yield { kind: 'file', getFile: async () => ({ size: 31 }) } } }
    const pack = { async *values() { yield { kind: 'directory', ...files } } }
    const store = { getDirectoryHandle: vi.fn(async () => pack), removeEntry }
    const root = { getDirectoryHandle: vi.fn(async () => store) }
    vi.stubGlobal('navigator', { storage: { getDirectory: async () => root } })
    const summary = (await inspectAllLocalModelCaches()).find((item) => item.id === 'moss-tts')!
    expect(summary).toMatchObject({ entryCount: 1, totalBytes: 31, downloaded: true })
    expect(root.getDirectoryHandle).toHaveBeenCalledWith('nano-reader-browser-model-store')
    expect(store.getDirectoryHandle).toHaveBeenCalledWith('freecut-moss-tts')
    expect(await clearLocalModelCache(summary)).toBe(true)
    expect(removeEntry).toHaveBeenCalledWith('freecut-moss-tts', { recursive: true })
  })

  it('handles a missing MOSS store without a failed clear or a created directory', async () => {
    const getDirectoryHandle = vi.fn(async () => { throw new DOMException('Missing', 'NotFoundError') })
    vi.stubGlobal('navigator', { storage: { getDirectory: async () => ({ getDirectoryHandle }) } })
    const summary = (await inspectAllLocalModelCaches()).find((item) => item.id === 'moss-tts')!
    expect(summary).toMatchObject({ exists: false, inspectionState: 'ready' })
    expect(await clearLocalModelCache(summary)).toBe(false)
    expect(getDirectoryHandle).toHaveBeenCalledWith('nano-reader-browser-model-store')
  })

  it('omits disabled engines including secondary voice and OPFS storage', async () => {
    const getDirectory = vi.fn()
    vi.stubGlobal('navigator', { storage: { getDirectory } })
    const disabledOptionalFeatures = ['kokoro-tts', 'musicgen', 'clap', 'supertonic-tts', 'moss-tts']
    vi.stubGlobal('window', { editorHost: { networkPolicy: { disabledOptionalFeatures } } })
    mockModelCaches({})
    expect((await inspectAllLocalModelCaches()).map(({ id }) => id).sort()).toEqual(['clip', 'lfm', 'minilm', 'rife'])
    expect(getDirectory).not.toHaveBeenCalled()
  })
})
