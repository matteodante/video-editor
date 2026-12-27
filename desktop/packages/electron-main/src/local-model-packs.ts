import { createHash } from 'node:crypto'
import { lstat, open } from 'node:fs/promises'
import path from 'node:path'
import { Readable } from 'node:stream'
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

function roots(options: Roots): string[] {
  return [options.modelsRoot, options.localModelsDir, options.bundledModelsDir]
    .filter((root): root is string => !!root && path.isAbsolute(root) && !/^[/\\]{2}/.test(root))
}

// Only host-pinned paths are eligible. Never follow links out of a user-writable pack.
async function verifiedFile(root: string, relative: string, digest: string, bytes?: number) {
  if (!/^[a-f0-9]{64}$/i.test(digest)) throw new Error('Invalid model checksum')
  let file = root
  if (!(await lstat(root)).isDirectory()) throw new Error('Invalid model root')
  for (const segment of relative.split('/')) {
    if (!/^[\w-][\w.-]*$/.test(segment)) throw new Error('Invalid model path')
    file = path.join(file, segment)
    if ((await lstat(file)).isSymbolicLink()) throw new Error('Invalid model link')
  }
  const handle = await open(file, 'r')
  try {
    const stat = await handle.stat()
    if (!stat.isFile() || (bytes !== undefined && stat.size !== bytes)) throw new Error('Invalid model file')
    const hash = createHash('sha256')
    for await (const chunk of handle.createReadStream({ autoClose: false })) hash.update(chunk)
    if (hash.digest('hex') !== digest.toLowerCase()) throw new Error('Model checksum mismatch')
    return { handle, size: stat.size }
  } catch (error) {
    await handle.close()
    throw error
  }
}

/** Native inference needs one complete pack in one root, including files already present at the expected size. */
export async function resolveLocalModelPack(options: Roots, model: VisionModelInfo): Promise<string | null> {
  for (const root of roots(options)) {
    try {
      for (const file of model.files) {
        const { handle } = await verifiedFile(root, model.id + '/' + file.name, file.sha256, file.bytes)
        await handle.close()
      }
      return root
    } catch {
      // An incomplete user copy must not shadow a valid bundled pack.
    }
  }
  return null
}

const PREFIX = '/__local_models/'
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
    const key = pathname.slice(PREFIX.length)
    const digest = options.localModelSha256?.[key]
    const denied = Object.entries(optionalRepos).some(([repo, feature]) =>
      key.toLowerCase().startsWith(repo + '/') && options.disabledOptionalFeatures?.includes(feature))
    if (typeof digest === 'string' && !denied) {
      for (const root of roots(options)) {
        const file = await verifiedFile(root, key, digest).catch(() => null)
        if (!file) continue
        const stream = file.handle.createReadStream({ start: 0, autoClose: true })
        return new Response(Readable.toWeb(stream) as ReadableStream<Uint8Array>, {
          headers: {
            'Content-Length': String(file.size),
            'Content-Type': key.endsWith('.json') ? 'application/json' : 'application/octet-stream',
            'Cache-Control': 'no-store',
          },
        })
      }
    }
    return new Response('Verified local model file unavailable', { status: 404 })
  }
}
