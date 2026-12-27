import { offlineOnly, requireFeature } from './host-policy'

function modelUrl(url: string): string {
  if (isSupertonicAsset(url)) requireFeature('supertonic-tts')
  if (!offlineOnly()) return url
  if (url !== RIFE_MODEL_URL && !isSupertonicAsset(url)) throw new Error('Unknown offline model')
  return '/__local_models/' + new URL(url).pathname.slice(1).replace('/resolve/main/', '/')
}

export const ONNX_MODEL_CACHE_NAME = 'onnx-model-cache'
export const RIFE_MODEL_URL =
  'https://huggingface.co/walterlow/RIFE_fp32_timestep/resolve/main/RIFE_fp32_timestep.onnx'
export const SUPERTONIC_ASSETS_URL =
  'https://huggingface.co/spaces/Supertone/supertonic-3/resolve/main/assets'

export function isSupertonicAsset(url: string): boolean {
  return url.startsWith(`${SUPERTONIC_ASSETS_URL}/`)
}

function getCacheStorage(): CacheStorage | null {
  if (typeof globalThis === 'undefined' || !('caches' in globalThis)) {
    return null
  }
  try {
    return globalThis.caches
  } catch {
    return null
  }
}

async function openCache(): Promise<Cache | null> {
  const storage = getCacheStorage()
  if (!storage) {
    return null
  }
  try {
    return await storage.open(ONNX_MODEL_CACHE_NAME)
  } catch {
    return null
  }
}

async function readWithProgress(
  response: Response,
  onBytes: ProgressFn | undefined,
  fromCache: boolean,
  signal?: AbortSignal,
): Promise<ArrayBuffer> {
  signal?.throwIfAborted()
  if (!response.body || !onBytes) {
    return response.arrayBuffer()
  }

  const total = Number(response.headers.get('content-length')) || 0
  const reader = response.body.getReader()
  let received = 0

  if (total > 0) {
    const buffer = new Uint8Array(total)
    const tail: Uint8Array[] = []
    let prefixLen = 0

    for (;;) {
      signal?.throwIfAborted()
      const { done, value } = await reader.read()
      if (done) break
      if (tail.length === 0 && prefixLen + value.byteLength <= total) {
        buffer.set(value, prefixLen)
        prefixLen += value.byteLength
      } else {
        tail.push(value)
      }
      received += value.byteLength
      onBytes(received, total, fromCache)
    }

    if (tail.length === 0) {
      return prefixLen === total ? buffer.buffer : buffer.buffer.slice(0, prefixLen)
    }

    const merged = new Uint8Array(received)
    merged.set(buffer.subarray(0, prefixLen))
    let offset = prefixLen
    for (const chunk of tail) {
      merged.set(chunk, offset)
      offset += chunk.byteLength
    }
    return merged.buffer
  }

  const chunks: Uint8Array[] = []
  for (;;) {
    signal?.throwIfAborted()
    const { done, value } = await reader.read()
    if (done) break
    chunks.push(value)
    received += value.byteLength
    onBytes(received, total, fromCache)
  }

  const merged = new Uint8Array(received)
  let offset = 0
  for (const chunk of chunks) {
    merged.set(chunk, offset)
    offset += chunk.byteLength
  }
  return merged.buffer
}

type ProgressFn = (received: number, total: number, fromCache: boolean) => void

const inFlightModelBytes = new Map<
  string,
  { promise: Promise<ArrayBuffer>; listeners: Set<ProgressFn> }
>()

async function downloadOnnxModelBytes(
  url: string,
  onBytes: ProgressFn,
  signal?: AbortSignal,
): Promise<ArrayBuffer> {
  signal?.throwIfAborted()
  const source = modelUrl(url)
  const cache = offlineOnly() ? null : await openCache()
  const cached = cache ? await cache.match(url).catch(() => undefined) : undefined

  if (cached) {
    return readWithProgress(cached, onBytes, true, signal)
  }

  const response = await fetch(source, signal ? { signal } : undefined)
  if (!response.ok || !response.body) {
    if (offlineOnly()) throw new Error(`Verified local model unavailable: ${source} (${response.status})`)
    throw new Error(`Failed to fetch ${url} (${response.status} ${response.statusText})`)
  }

  const contentType = response.headers.get('content-type') ?? 'application/octet-stream'
  const bytes = await readWithProgress(response, onBytes, false, signal)
  signal?.throwIfAborted()

  if (cache) {
    const cacheable = new Response(bytes, {
      headers: {
        'content-type': contentType,
        'content-length': String(bytes.byteLength),
      },
    })
    await cache.put(url, cacheable).catch(() => {})
  }

  return bytes
}

export function fetchOnnxModelBytes(
  url: string,
  onBytes?: ProgressFn,
  signal?: AbortSignal,
): Promise<ArrayBuffer> {
  const existing = inFlightModelBytes.get(url)
  if (existing) {
    if (onBytes) existing.listeners.add(onBytes)
    return existing.promise
  }

  const listeners = new Set<ProgressFn>()
  if (onBytes) listeners.add(onBytes)
  const broadcast: ProgressFn = (received, total, fromCache) => {
    for (const fn of listeners) fn(received, total, fromCache)
  }

  const promise = downloadOnnxModelBytes(url, broadcast, signal).finally(() => {
    inFlightModelBytes.delete(url)
  })
  inFlightModelBytes.set(url, { promise, listeners })
  return promise
}

async function fetchOnnxModelText(url: string, signal?: AbortSignal): Promise<string> {
  signal?.throwIfAborted()
  const source = modelUrl(url)
  const cache = offlineOnly() ? null : await openCache()
  const cached = cache ? await cache.match(url).catch(() => undefined) : undefined
  if (cached) {
    return cached.text()
  }

  const response = await fetch(source, signal ? { signal } : undefined)
  if (!response.ok) {
    if (offlineOnly()) throw new Error(`Verified local model unavailable: ${source} (${response.status})`)
    throw new Error(`Failed to fetch ${url} (${response.status} ${response.statusText})`)
  }
  const cacheable = cache ? response.clone() : null
  const text = await response.text()
  signal?.throwIfAborted()
  if (cache && cacheable) {
    await cache.put(url, cacheable).catch(() => {})
  }
  return text
}

export async function fetchOnnxModelJson<T>(url: string, signal?: AbortSignal): Promise<T> {
  return JSON.parse(await fetchOnnxModelText(url, signal)) as T
}
