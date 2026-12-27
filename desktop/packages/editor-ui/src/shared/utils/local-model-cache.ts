import { featureEnabled } from './host-policy'
import { clearMossCache, inspectMossCache, supportsMossCache } from './moss-cache'
import {
  MUSICGEN_MODEL_IDS,
  getMusicgenModelDefinition,
  type MusicgenModelId,
} from './musicgen-models'
import { isSupertonicAsset, ONNX_MODEL_CACHE_NAME, RIFE_MODEL_URL } from './onnx-model-cache'

export const TRANSFORMERS_CACHE_NAME = 'transformers-cache'
const WHISPER_CACHE_MATCH_FRAGMENTS = ['/onnx-community/whisper-']
export const LFM_CACHE_MATCH_FRAGMENTS = ['/liquidai/lfm2.5-vl-450m-onnx/']
const KOKORO_TTS_CACHE_MATCH_FRAGMENTS = ['/onnx-community/kokoro-82m-v1.0-onnx/']

type LocalModelCacheId =
  | 'clip'
  | 'minilm'
  | 'clap'
  | 'moss-tts'
  | 'kokoro-voices'
  | 'whisper'
  | 'lfm'
  | 'gemma'
  | MusicgenModelId
  | 'kokoro-tts'
  | 'parakeet'
  | 'supertonic-tts'
  | 'rife'
  | `native:${string}`

type ModelCacheMatcher = readonly string[] | ((url: string) => boolean)

export interface LocalModelCacheDefinition {
  id: LocalModelCacheId
  label: string
  description: string
  cacheName: string
  match?: ModelCacheMatcher
  /** A browser copy only earlier versions downloaded; listed while it still takes space, so it can be cleared. */
  legacy?: boolean
}

/** The `cacheName` of the speech models the native engine keeps on disk. */
const NATIVE_MODEL_CACHE_NAME = 'native-disk'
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

const MUSICGEN_MODEL_CACHE_DEFINITIONS: LocalModelCacheDefinition[] = MUSICGEN_MODEL_IDS.map(
  (id) => {
    const definition = getMusicgenModelDefinition(id)

    return {
      id,
      label: definition.label,
      description: `${definition.label} model files and tokenizers.`,
      cacheName: TRANSFORMERS_CACHE_NAME,
      match: [...definition.cacheMatchFragments],
    }
  },
)

const LOCAL_MODEL_CACHE_DEFINITIONS: LocalModelCacheDefinition[] = [
  {
    id: 'whisper',
    label: 'Whisper',
    description: 'Whisper ONNX files the browser transcription of earlier versions downloaded.',
    cacheName: TRANSFORMERS_CACHE_NAME,
    match: WHISPER_CACHE_MATCH_FRAGMENTS,
    legacy: true,
  },
  {
    id: 'lfm',
    label: 'LFM',
    description: 'LFM 2.5 VL scene-captioning ONNX model files and processor assets.',
    cacheName: TRANSFORMERS_CACHE_NAME,
    match: LFM_CACHE_MATCH_FRAGMENTS,
  },
  {
    id: 'gemma',
    label: 'Gemma',
    description: 'Gemma files the scene detection of earlier versions downloaded.',
    cacheName: TRANSFORMERS_CACHE_NAME,
    match: ['/onnx-community/gemma-4-e4b-it-onnx/'],
    legacy: true,
  },
  {
    id: 'clip', label: 'CLIP', description: 'Image and text embeddings.',
    cacheName: TRANSFORMERS_CACHE_NAME, match: ['/xenova/clip-vit-base-patch32/'],
  },
  {
    id: 'minilm', label: 'MiniLM', description: 'Text embeddings.',
    cacheName: TRANSFORMERS_CACHE_NAME, match: ['/xenova/all-minilm-l6-v2/'],
  },
  {
    id: 'clap', label: 'CLAP', description: 'Audio confidence for filler words.',
    cacheName: TRANSFORMERS_CACHE_NAME, match: ['/xenova/clap-htsat-unfused/'],
  },
  {
    id: 'kokoro-voices', label: 'Kokoro voices', description: 'Kokoro voice presets.',
    cacheName: 'kokoro-voices',
    match: ['/onnx-community/kokoro-82m-v1.0-onnx/resolve/main/voices/'],
  },
  {
    id: 'moss-tts', label: 'MOSS TTS', description: 'Nano speech model and audio tokenizer.',
    cacheName: 'moss-opfs',
  },
  ...MUSICGEN_MODEL_CACHE_DEFINITIONS,
  {
    id: 'kokoro-tts',
    label: 'Kokoro TTS',
    description: 'Kokoro ONNX model weights and tokenizer files.',
    cacheName: TRANSFORMERS_CACHE_NAME,
    match: KOKORO_TTS_CACHE_MATCH_FRAGMENTS,
  },
  {
    id: 'parakeet',
    label: 'Parakeet',
    description: 'Parakeet files the browser transcription of earlier versions downloaded.',
    cacheName: ONNX_MODEL_CACHE_NAME,
    match: (url) => /^\/[^/]+\/parakeet-tdt-0\.6b-v3-optimized-onnx\//i.test(new URL(url).pathname),
    legacy: true,
  },
  {
    id: 'supertonic-tts',
    label: 'Supertonic TTS',
    description: 'Supertonic TTS ONNX models, tokenizer configs, and voice styles.',
    cacheName: ONNX_MODEL_CACHE_NAME,
    match: isSupertonicAsset,
  },
  {
    id: 'rife',
    label: 'RIFE',
    description: 'RIFE frame interpolation model, used to render higher-frame-rate video.',
    cacheName: ONNX_MODEL_CACHE_NAME,
    match: (url) => url === RIFE_MODEL_URL,
  },
]

function cacheEnabled({ id }: LocalModelCacheDefinition): boolean {
  switch (id) {
    case 'musicgen-small': return featureEnabled('musicgen')
    case 'kokoro-voices': return featureEnabled('kokoro-tts')
    case 'kokoro-tts':
    case 'moss-tts':
    case 'supertonic-tts':
    case 'clap': return featureEnabled(id)
    default: return true
  }
}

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
  return getCacheStorage() !== null || Boolean(globalThis.window?.editorHost?.ai?.models)
    || (featureEnabled('moss-tts') && supportsMossCache())
}

function matchesCacheEntry(url: string, match: ModelCacheMatcher): boolean {
  const parsed = new URL(url)
  if (parsed.origin !== 'https://huggingface.co' || parsed.username || parsed.password) return false
  if (typeof match === 'function') return match(url)
  const pathname = parsed.pathname.toLowerCase()
  return match.some((fragment) => fragment.length > 0 && pathname.startsWith(fragment.toLowerCase()))
}

export async function hasCachedModelEntries(
  cacheName: string,
  match: readonly string[],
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
    return requests.some((request) => matchesCacheEntry(request.url, match))
  } catch {
    return false
  }
}

export async function deleteCachedModelEntries(
  cacheName: string,
  match: ModelCacheMatcher,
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
    const matchingRequests = requests.filter((request) =>
      matchesCacheEntry(request.url, match),
    )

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
  return definition.match !== undefined && matchesCacheEntry(request.url, definition.match)
}

async function inspectLocalModelCache(
  definition: LocalModelCacheDefinition,
): Promise<LocalModelCacheSummary> {
  if (definition.id === 'moss-tts') {
    try {
      const stats = await withTimeout(inspectMossCache(), 'Reading MOSS cache')
      const exists = stats.entryCount > 0
      return { ...definition, ...stats, exists, downloaded: exists, supported: true,
        sizeStatus: 'exact', inspectionState: 'ready' }
    } catch (error) {
      return createUnavailableSummary(definition, String(error).includes('timed out') ? 'timed-out' : 'error')
    }
  }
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
  return models.filter((model) => !model.readOnly).map((model) => ({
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
    Promise.all(LOCAL_MODEL_CACHE_DEFINITIONS
      .filter(cacheEnabled)
      .filter(({ id }) => id === 'moss-tts' ? supportsMossCache() : !!getCacheStorage())
      .map(inspectLocalModelCache)),
  ])
  return [
    ...nativeSummaries,
    ...browserSummaries.filter((summary) => !summary.legacy || summary.downloaded),
  ]
}

export async function clearLocalModelCache(
  definition: LocalModelCacheDefinition,
): Promise<boolean> {
  if (!cacheEnabled(definition)) return false
  if (definition.id === 'moss-tts') return clearMossCache()
  if (definition.cacheName === NATIVE_MODEL_CACHE_NAME) {
    const ai = globalThis.window?.editorHost?.ai
    if (!ai) return false
    return ai.removeModel(definition.id.slice(NATIVE_MODEL_ID_PREFIX.length))
  }

  const cacheStorage = getCacheStorage()
  if (!cacheStorage) {
    return false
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
