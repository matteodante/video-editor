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
