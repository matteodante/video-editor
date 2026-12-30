import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { lstat, open, type FileHandle } from 'node:fs/promises'
import path from 'node:path'
import type { HostNetworkPolicy } from '@editor/host-bridge'
import type { VisionModelInfo } from './engine-host-env'

export interface LocalPackOptions extends HostNetworkPolicy {
  /**
   * Trusted SHA-256 pins from the embedding application, never from an imported pack.
   * Keys are repository-relative to a model root, e.g. Xenova/all-MiniLM-L6-v2/config.json
   * (omit the hub's resolve/main segments). Native speech uses the engine's own manifest.
   */
  readonly localModelSha256?: Readonly<Record<string, string>>
  /** Optional user-selected local pack root. */
  readonly localModelsDir?: string
}

interface Roots extends LocalPackOptions {
  readonly modelsRoot: string
  readonly bundledModelsDir: string
}

const SMALL_FILE_MAX_BYTES = 4 * 1024 * 1024
const READ_CHUNK_BYTES = 256 * 1024
const BASE_HEADERS = {
  'Cross-Origin-Resource-Policy': 'same-origin',
  'Cache-Control': 'no-store',
} as const

function roots(options: Roots): string[] {
  return [options.modelsRoot, options.localModelsDir, options.bundledModelsDir]
    .filter((root): root is string => !!root && path.isAbsolute(root) && !/^[/\\]{2}/.test(root))
}

async function resolveVerifiedPath(root: string, relative: string): Promise<string> {
  if (!(await lstat(root)).isDirectory()) throw new Error('Invalid model root')
  const segments = relative.split('/')
  let file = root
  for (let i = 0; i < segments.length; i += 1) {
    const segment = segments[i]!
    if (!/^[\w-][\w.-]*$/.test(segment)) throw new Error('Invalid model path')
    file = path.join(file, segment)
    const st = await lstat(file)
    if (st.isSymbolicLink()) throw new Error('Invalid model link')
    const isLeaf = i === segments.length - 1
    if (isLeaf ? !st.isFile() : !st.isDirectory()) throw new Error('Invalid model file')
  }
  return file
}

function openVerifiedFile(file: string): Promise<FileHandle> {
  return open(file, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0))
}

// Only host-pinned paths are eligible. Never follow links or open non-regular files (e.g. FIFOs).
async function verifiedFile(
  root: string,
  relative: string,
  digest: string,
  options?: { bytes?: number; bufferSmall?: boolean; signal?: AbortSignal },
): Promise<{ size: number; data: Uint8Array<ArrayBuffer> | null }> {
  options?.signal?.throwIfAborted()
  if (!/^[a-f0-9]{64}$/i.test(digest)) throw new Error('Invalid model checksum')
  const expectedDigest = digest.toLowerCase()
  const file = await resolveVerifiedPath(root, relative)
  options?.signal?.throwIfAborted()
  const handle = await openVerifiedFile(file)
  try {
    const stat = await handle.stat()
    if (!stat.isFile() || (options?.bytes !== undefined && stat.size !== options.bytes)) {
      throw new Error('Invalid model file')
    }
    const shouldBuffer = options?.bufferSmall === true && stat.size <= SMALL_FILE_MAX_BYTES
    const buffered = shouldBuffer ? new Uint8Array(stat.size) : null
    const scratch = new Uint8Array(Math.min(READ_CHUNK_BYTES, Math.max(1, stat.size)))
    const hash = createHash('sha256')
    let total = 0
    for (;;) {
      options?.signal?.throwIfAborted()
      const target = buffered ? buffered : scratch
      const offset = buffered ? total : 0
      const length = buffered ? stat.size - total : scratch.length
      if (buffered && length === 0) {
        const probe = new Uint8Array(1)
        const { bytesRead: extra } = await handle.read(probe, 0, 1, total)
        if (extra > 0) throw new Error('Model file size changed')
        break
      }
      const { bytesRead } = await handle.read(target, offset, length, total)
      options?.signal?.throwIfAborted()
      if (bytesRead === 0) break
      const slice = target.subarray(offset, offset + bytesRead)
      total += bytesRead
      hash.update(slice)
    }
    if (total !== stat.size) throw new Error('Model file size changed')
    if (hash.digest('hex') !== expectedDigest) throw new Error('Model checksum mismatch')
    return { size: total, data: buffered }
  } finally {
    await handle.close()
  }
}

function createVerifyingStream(
  root: string,
  relative: string,
  expectedDigest: string,
  expectedSize: number,
  signal?: AbortSignal,
): ReadableStream<Uint8Array> {
  let handle: FileHandle | null = null
  let offset = 0
  let closed = false
  let onAbort: (() => void) | null = null
  const hash = createHash('sha256')

  const cleanup = async () => {
    if (onAbort && signal) {
      signal.removeEventListener('abort', onAbort)
      onAbort = null
    }
    const current = handle
    handle = null
    if (current) await current.close().catch(() => {})
  }

  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      if (closed) return
      if (signal?.aborted) {
        closed = true
        await cleanup()
        controller.error(signal.reason ?? new Error('Model read aborted'))
        return
      }
      try {
        if (!handle) {
          const file = await resolveVerifiedPath(root, relative)
          if (closed || signal?.aborted) return
          const opened = await openVerifiedFile(file)
          if (closed || signal?.aborted) {
            await opened.close().catch(() => {})
            return
          }
          handle = opened
          if (signal) {
            onAbort = () => {
              closed = true
              void cleanup()
              try {
                controller.error(signal.reason ?? new Error('Model read aborted'))
              } catch {
                // controller already closed or errored
              }
            }
            signal.addEventListener('abort', onAbort, { once: true })
          }
          const st = await handle.stat()
          if (!st.isFile() || st.size !== expectedSize) {
            throw new Error('Model file changed before read')
          }
        }
        const remaining = expectedSize - offset
        if (remaining === 0) {
          const probe = new Uint8Array(1)
          const { bytesRead: extra } = await handle.read(probe, 0, 1, offset)
          closed = true
          await cleanup()
          if (extra > 0) throw new Error('Model file grew during read')
          if (hash.digest('hex') !== expectedDigest) throw new Error('Model checksum mismatch')
          controller.close()
          return
        }
        const buf = new Uint8Array(Math.min(READ_CHUNK_BYTES, remaining))
        const { bytesRead } = await handle.read(buf, 0, buf.length, offset)
        if (closed) {
          await cleanup()
          return
        }
        if (bytesRead === 0) {
          throw new Error('Model file truncated during read')
        }
        const chunk = buf.subarray(0, bytesRead)
        offset += bytesRead
        hash.update(chunk)
        if (offset === expectedSize) {
          const probe = new Uint8Array(1)
          const { bytesRead: extra } = await handle.read(probe, 0, 1, offset)
          closed = true
          await cleanup()
          if (extra > 0) throw new Error('Model file grew during read')
          if (hash.digest('hex') !== expectedDigest) throw new Error('Model checksum mismatch')
          controller.enqueue(chunk)
          controller.close()
        } else {
          controller.enqueue(chunk)
        }
      } catch (error) {
        closed = true
        await cleanup()
        try {
          controller.error(error)
        } catch {
          // controller already closed or errored
        }
      }
    },
    async cancel() {
      closed = true
      await cleanup()
    },
  }, { highWaterMark: 0 })
}

/** Native inference needs one complete pack in one root, including files already present at the expected size. */
export async function resolveLocalModelPack(
  options: Roots,
  model: VisionModelInfo,
  signal?: AbortSignal,
): Promise<string | null> {
  signal?.throwIfAborted()
  for (const root of roots(options)) {
    signal?.throwIfAborted()
    try {
      for (const file of model.files) {
        signal?.throwIfAborted()
        await verifiedFile(root, model.id + '/' + file.name, file.sha256, { bytes: file.bytes, signal })
      }
      return root
    } catch {
      signal?.throwIfAborted()
      // An incomplete user copy must not shadow a valid bundled pack.
    }
  }
  return null
}

const PREFIX = '/__local_models/'
const OFFLINE_BLOCKED_FEATURES = new Set(['kokoro-tts', 'moss-tts'])
const optionalRepos: Record<string, string> = {
  'xenova/musicgen-small': 'musicgen',
  'xenova/clap-htsat-unfused': 'clap',
  'onnx-community/kokoro-82m-v1.0-onnx': 'kokoro-tts',
  'spaces/supertone/supertonic-3': 'supertonic-tts',
  'openmoss-team/moss-tts-nano-100m-onnx': 'moss-tts',
  'openmoss-team/moss-audio-tokenizer-nano-onnx': 'moss-tts',
}

/** A same-origin route on the app's custom protocol. No redirects, filesystem URLs or network fallback. */
export function withLocalModelPacks(options: Roots, serveUi: (request: Request) => Response) {
  return async (request: Request): Promise<Response> => {
    const pathname = new URL(request.url).pathname
    if (!pathname.startsWith(PREFIX)) return serveUi(request)
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return new Response('Method Not Allowed', {
        status: 405,
        headers: { ...BASE_HEADERS, Allow: 'GET, HEAD' },
      })
    }
    const key = pathname.slice(PREFIX.length)
    const digest = options.localModelSha256 && Object.hasOwn(options.localModelSha256, key)
      ? options.localModelSha256[key]
      : undefined
    const denied = Object.entries(optionalRepos).some(([repo, feature]) =>
      key.toLowerCase().startsWith(repo + '/') && (
        options.disabledOptionalFeatures?.includes(feature) ||
        (options.offlineOnly === true && OFFLINE_BLOCKED_FEATURES.has(feature))
      ))
    if (typeof digest === 'string' && !denied) {
      for (const root of roots(options)) {
        const file = await verifiedFile(root, key, digest, { bufferSmall: request.method === 'GET' }).catch(() => null)
        if (!file) continue
        const headers = {
          ...BASE_HEADERS,
          'Content-Length': String(file.size),
          'Content-Type': key.endsWith('.json') ? 'application/json' : 'application/octet-stream',
        }
        if (request.method === 'HEAD') {
          return new Response(null, { status: 200, headers })
        }
        if (file.data !== null) {
          return new Response(file.data, { status: 200, headers })
        }
        const stream = createVerifyingStream(root, key, digest.toLowerCase(), file.size, request.signal)
        return new Response(stream, { status: 200, headers })
      }
    }
    return new Response('Verified local model file unavailable', { status: 404, headers: BASE_HEADERS })
  }
}
