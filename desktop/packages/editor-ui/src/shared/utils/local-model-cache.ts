import {
  SCENE_VERIFICATION_MODEL_CACHE_DESCRIPTIONS,
  SCENE_VERIFICATION_MODEL_CACHE_MATCH_FRAGMENTS,
  SCENE_VERIFICATION_MODEL_IDS,
  SCENE_VERIFICATION_MODEL_LABELS,
  type SceneVerificationModelId,
} from './scene-verification-models'
import {
  MUSICGEN_MODEL_IDS,
  getMusicgenModelDefinition,
  type MusicgenModelId,
} from './musicgen-models'
import { ONNX_MODEL_CACHE_NAME } from './onnx-model-cache'

export const TRANSFORMERS_CACHE_NAME = 'transformers-cache'
const WHISPER_CACHE_MATCH_FRAGMENTS = ['/onnx-community/whisper-']
const KOKORO_TTS_CACHE_MATCH_FRAGMENTS = ['/onnx-community/kokoro-82m-v1.0-onnx/']

export type LocalModelCacheId =
  | 'whisper'
  | SceneVerificationModelId
  | MusicgenModelId
  | 'kokoro-tts'
  | 'parakeet'
  | 'supertonic-tts'
  | 'rife'
  | `native:${string}`

export interface LocalModelCacheDefinition {
  id: LocalModelCacheId
  label: string
  description: string
  cacheName: string
  matchPathFragments?: string[]
  /** A browser copy only earlier versions downloaded; listed while it still takes space, so it can be cleared. */
  legacy?: boolean
}

/** The `cacheName` of the speech models the native engine keeps on disk. */
export const NATIVE_MODEL_CACHE_NAME = 'native-disk'
const NATIVE_MODEL_ID_PREFIX = 'native:'

export interface LocalModelCacheSummary extends LocalModelCacheDefinition {
  supported: boolean
  exists: boolean
  downloaded: boolean
  entryCount: number
  totalBytes: number
  sizeStatus: 'exact' | 'partial' | 'unavailable'
  inspectionState: 'ready' | 'timed-out' | 'error'
}

const SCENE_VERIFICATION_MODEL_CACHE_DEFINITIONS: LocalModelCacheDefinition[] =
  SCENE_VERIFICATION_MODEL_IDS.map((id) => ({
    id,
    label: SCENE_VERIFICATION_MODEL_LABELS[id],
    description: SCENE_VERIFICATION_MODEL_CACHE_DESCRIPTIONS[id],
    cacheName: TRANSFORMERS_CACHE_NAME,
    matchPathFragments: [...SCENE_VERIFICATION_MODEL_CACHE_MATCH_FRAGMENTS[id]],
  }))

const MUSICGEN_MODEL_CACHE_DEFINITIONS: LocalModelCacheDefinition[] = MUSICGEN_MODEL_IDS.map(
  (id) => {
    const definition = getMusicgenModelDefinition(id)

    return {
      id,
      label: definition.label,
      description: `${definition.label} model files and tokenizers.`,
      cacheName: TRANSFORMERS_CACHE_NAME,
      matchPathFragments: [...definition.cacheMatchFragments],
    }
  },
)

export const LOCAL_MODEL_CACHE_DEFINITIONS: LocalModelCacheDefinition[] = [
  {
    id: 'whisper',
    label: 'Whisper',
    description: 'Whisper ONNX files the browser transcription of earlier versions downloaded.',
    cacheName: TRANSFORMERS_CACHE_NAME,
    matchPathFragments: WHISPER_CACHE_MATCH_FRAGMENTS,
    legacy: true,
  },
  ...SCENE_VERIFICATION_MODEL_CACHE_DEFINITIONS,
  ...MUSICGEN_MODEL_CACHE_DEFINITIONS,
  {
    id: 'kokoro-tts',
    label: 'Kokoro TTS',
    description: 'Kokoro ONNX model weights and tokenizer files.',
    cacheName: TRANSFORMERS_CACHE_NAME,
    matchPathFragments: KOKORO_TTS_CACHE_MATCH_FRAGMENTS,
  },
  {
    id: 'parakeet',
    label: 'Parakeet',
    description: 'Parakeet files the browser transcription of earlier versions downloaded.',
    cacheName: ONNX_MODEL_CACHE_NAME,
    matchPathFragments: ['/parakeet-tdt-0.6b-v3-optimized-onnx/'],
    legacy: true,
  },
  {
    id: 'supertonic-tts',
    label: 'Supertonic TTS',
    description: 'Supertonic TTS ONNX models, tokenizer configs, and voice styles.',
    cacheName: ONNX_MODEL_CACHE_NAME,
    matchPathFragments: ['/supertonic-3/'],
  },
  {
    id: 'rife',
    label: 'RIFE',
    description: 'RIFE frame interpolation model, used to render higher-frame-rate video.',
    cacheName: ONNX_MODEL_CACHE_NAME,
    matchPathFragments: ['/RIFE_fp32_timestep/'],
  },
]

function getCacheStorage(): CacheStorage | null {
  if (typeof globalThis === 'undefined' || !('caches' in globalThis)) {
    return null
  }

  return globalThis.caches
}

const CACHE_OPERATION_TIMEOUT_MS = 1500
const CACHE_MATCH_TIMEOUT_MS = 150

function getCachedResponseSizeFromHeaders(response: Response): number | null {
  const headerValue = response.headers.get('content-length')
  if (!headerValue) {
    return null
  }

  const parsedValue = Number(headerValue)
  return Number.isFinite(parsedValue) && parsedValue >= 0 ? parsedValue : null
}

function createUnavailableSummary(
  definition: LocalModelCacheDefinition,
  inspectionState: LocalModelCacheSummary['inspectionState'],
): LocalModelCacheSummary {
  return {
    ...definition,
    supported: true,
    exists: false,
    downloaded: false,
    entryCount: 0,
    totalBytes: 0,
    sizeStatus: 'unavailable',
    inspectionState,
  }
}

async function withTimeout<T>(
  promise: Promise<T>,
  label: string,
  timeoutMs = CACHE_OPERATION_TIMEOUT_MS,
): Promise<T> {
  let timeoutId: ReturnType<typeof setTimeout> | null = null

  try {
    return await Promise.race([
      promise,
      new Promise<T>((_, reject) => {
        timeoutId = setTimeout(() => {
          reject(new Error(`${label} timed out after ${timeoutMs}ms`))
        }, timeoutMs)
      }),
    ])
  } finally {
    if (timeoutId !== null) {
      clearTimeout(timeoutId)
    }
  }
}

export function supportsLocalModelCacheInspection(): boolean {
  return getCacheStorage() !== null || Boolean(window.editorHost?.ai?.models)
}

export async function hasCachedModelEntries(
  cacheName: string,
  matchPathFragments: readonly string[],
): Promise<boolean> {
  const cacheStorage = getCacheStorage()
  if (!cacheStorage) return false

  try {
    const hasMethod = 'has' in cacheStorage && typeof cacheStorage.has === 'function'
    const cacheExists = hasMethod
      ? await cacheStorage.has(cacheName)
      : (await cacheStorage.keys()).includes(cacheName)
    if (!cacheExists) return false

    const cache = await cacheStorage.open(cacheName)
    const requests = await cache.keys()
    return requests.some((request) => {
      const requestUrl = request.url.toLowerCase()
      return matchPathFragments.some((fragment) => requestUrl.includes(fragment))
    })
  } catch {
    return false
  }
}

export async function deleteCachedModelEntries(
  cacheName: string,
  matchPathFragments: readonly string[],
): Promise<number> {
  const cacheStorage = getCacheStorage()
  if (!cacheStorage) return 0

  try {
    const hasMethod = 'has' in cacheStorage && typeof cacheStorage.has === 'function'
    const cacheExists = hasMethod
      ? await cacheStorage.has(cacheName)
      : (await cacheStorage.keys()).includes(cacheName)
    if (!cacheExists) return 0

    const cache = await cacheStorage.open(cacheName)
    const requests = await cache.keys()
    const matchingRequests = requests.filter((request) => {
      const requestUrl = request.url.toLowerCase()
      return matchPathFragments.some((fragment) => requestUrl.includes(fragment))
    })

    const results = await Promise.all(matchingRequests.map((request) => cache.delete(request)))
    return results.filter(Boolean).length
  } catch {
    return 0
  }
}

function matchesDefinitionRequest(
  definition: LocalModelCacheDefinition,
  request: Request,
): boolean {
  if (!definition.matchPathFragments || definition.matchPathFragments.length === 0) {
    return true
  }

  const requestUrl = request.url.toLowerCase()
  return definition.matchPathFragments.some((fragment) => requestUrl.includes(fragment))
}

async function inspectLocalModelCache(
  definition: LocalModelCacheDefinition,
): Promise<LocalModelCacheSummary> {
  const cacheStorage = getCacheStorage()
  if (!cacheStorage) {
    return {
      ...definition,
      supported: false,
      exists: false,
      downloaded: false,
      entryCount: 0,
      totalBytes: 0,
      sizeStatus: 'unavailable',
      inspectionState: 'error',
    }
  }

  try {
    const hasMethod = 'has' in cacheStorage && typeof cacheStorage.has === 'function'
    const cacheExists = hasMethod
      ? await withTimeout(
          cacheStorage.has(definition.cacheName),
          `Checking ${definition.cacheName}`,
        )
      : (await withTimeout(cacheStorage.keys(), 'Listing cache buckets')).includes(
          definition.cacheName,
        )

    if (!cacheExists) {
      return {
        ...definition,
        supported: true,
        exists: false,
        downloaded: false,
        entryCount: 0,
        totalBytes: 0,
        sizeStatus: 'unavailable',
        inspectionState: 'ready',
      }
    }

    const cache = await withTimeout(
      cacheStorage.open(definition.cacheName),
      `Opening ${definition.cacheName}`,
    )
    const requests = await withTimeout(cache.keys(), `Reading ${definition.cacheName}`)
    const matchingRequests = requests.filter((request) =>
      matchesDefinitionRequest(definition, request),
    )

    if (matchingRequests.length === 0) {
      return {
        ...definition,
        supported: true,
        exists: false,
        downloaded: false,
        entryCount: 0,
        totalBytes: 0,
        sizeStatus: 'unavailable',
        inspectionState: 'ready',
      }
    }

    const sizeResults = await Promise.allSettled(
      matchingRequests.map(async (request) => {
        const response = await withTimeout(
          cache.match(request),
          `Matching ${definition.cacheName}`,
          CACHE_MATCH_TIMEOUT_MS,
        )

        if (!response) {
          return null
        }

        return getCachedResponseSizeFromHeaders(response)
      }),
    )

    let totalBytes = 0
    let resolvedCount = 0
    let sizedCount = 0

    for (const result of sizeResults) {
      if (result.status !== 'fulfilled') {
        continue
      }

      resolvedCount += 1
      if (result.value === null) {
        continue
      }

      totalBytes += result.value
      sizedCount += 1
    }

    const sizeStatus: LocalModelCacheSummary['sizeStatus'] =
      sizedCount === 0
        ? 'unavailable'
        : sizedCount === matchingRequests.length && resolvedCount === matchingRequests.length
          ? 'exact'
          : 'partial'

    return {
      ...definition,
      supported: true,
      exists: true,
      downloaded: true,
      entryCount: matchingRequests.length,
      totalBytes,
      sizeStatus,
      inspectionState: 'ready',
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    if (message.includes('timed out')) {
      return createUnavailableSummary(definition, 'timed-out')
    }

    return createUnavailableSummary(definition, 'error')
  }
}

/** The speech models the native engine offers, installed or not; read from its model folder, no network. */
async function inspectNativeModels(): Promise<LocalModelCacheSummary[]> {
  const ai = globalThis.window?.editorHost?.ai
  if (!ai) return []
  const models = await ai.models()
  return models.map((model) => ({
    id: `${NATIVE_MODEL_ID_PREFIX}${model.id}`,
    label: model.label,
    description: `${model.label} speech model files of the native engine.`,
    cacheName: NATIVE_MODEL_CACHE_NAME,
    supported: true,
    exists: model.installed,
    downloaded: model.installed,
    entryCount: model.installed ? 1 : 0,
    totalBytes: model.installedBytes,
    sizeStatus: 'exact',
    inspectionState: 'ready',
  }))
}

export async function inspectAllLocalModelCaches(): Promise<LocalModelCacheSummary[]> {
  const [nativeSummaries, browserSummaries] = await Promise.all([
    inspectNativeModels(),
    getCacheStorage()
      ? Promise.all(LOCAL_MODEL_CACHE_DEFINITIONS.map((definition) => inspectLocalModelCache(definition)))
      : Promise.resolve([]),
  ])
  return [
    ...nativeSummaries,
    ...browserSummaries.filter((summary) => !summary.legacy || summary.downloaded),
  ]
}

export async function clearLocalModelCache(
  definition: LocalModelCacheDefinition,
): Promise<boolean> {
  if (definition.cacheName === NATIVE_MODEL_CACHE_NAME) {
    const ai = globalThis.window?.editorHost?.ai
    if (!ai) return false
    return ai.removeModel(definition.id.slice(NATIVE_MODEL_ID_PREFIX.length))
  }

  const cacheStorage = getCacheStorage()
  if (!cacheStorage) {
    return false
  }

  if (!definition.matchPathFragments || definition.matchPathFragments.length === 0) {
    return cacheStorage.delete(definition.cacheName)
  }

  const hasMethod = 'has' in cacheStorage && typeof cacheStorage.has === 'function'
  const cacheExists = hasMethod
    ? await withTimeout(cacheStorage.has(definition.cacheName), `Checking ${definition.cacheName}`)
    : (await withTimeout(cacheStorage.keys(), 'Listing cache buckets')).includes(
        definition.cacheName,
      )

  if (!cacheExists) {
    return false
  }

  const cache = await withTimeout(
    cacheStorage.open(definition.cacheName),
    `Opening ${definition.cacheName}`,
  )
  const requests = await withTimeout(cache.keys(), `Reading ${definition.cacheName}`)
  const matchingRequests = requests.filter((request) =>
    matchesDefinitionRequest(definition, request),
  )

  if (matchingRequests.length === 0) {
    return false
  }

  const deleteResults = await Promise.all(
    matchingRequests.map((request) =>
      withTimeout(cache.delete(request), `Clearing ${definition.label}`, CACHE_MATCH_TIMEOUT_MS),
    ),
  )

  return deleteResults.some(Boolean)
}
