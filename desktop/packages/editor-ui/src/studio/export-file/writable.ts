import { exportBeginUrl, exportWriteUrl } from './wire'

export interface ExportWriteChunk {
  readonly type: 'write'
  readonly data: Uint8Array
  readonly position: number
}

export type ExportOutputDestination =
  | { readonly kind: 'desktop-file'; readonly id: string }
  | { readonly kind: 'file-handle'; readonly handle: FileSystemFileHandle }

export interface OpenDestination {
  readonly writable: WritableStream<ExportWriteChunk>
  finish(): Promise<number>
  abort(): Promise<void>
}

const QUEUED_CHUNKS = 1

async function failure(response: Response): Promise<Error> {
  const body = (await response.text().catch(() => '')).trim()
  return new Error(body === '' ? `writing the export file failed (${response.status})` : body)
}

async function post(url: string, body: Uint8Array | null, fetchImpl: typeof fetch): Promise<void> {
  let response: Response
  try {
    response = await fetchImpl(url, {
      method: 'POST',
      cache: 'no-store',
      headers: { 'content-type': 'application/octet-stream' },
      body: body as BodyInit | null,
    })
  } catch (error) {
    throw new Error(
      `writing the export file failed: ${error instanceof Error ? error.message : String(error)}`,
    )
  }
  if (!response.ok) throw await failure(response)
}

export function openDesktopFile(id: string, fetchImpl: typeof fetch = fetch): OpenDestination {
  let size = 0
  let aborted = false
  const writable = new WritableStream<ExportWriteChunk>(
    {
      start: () => post(exportBeginUrl(id), null, fetchImpl),
      write: async (chunk) => {
        if (aborted) throw new Error('the export file was closed')
        await post(exportWriteUrl(id, chunk.position), chunk.data, fetchImpl)
        size = Math.max(size, chunk.position + chunk.data.byteLength)
      },
    },
    new CountQueuingStrategy({ highWaterMark: QUEUED_CHUNKS }),
  )
  return {
    writable,
    finish: () => Promise.resolve(size),
    abort: () => {
      aborted = true
      return Promise.resolve()
    },
  }
}

export async function openFileHandle(handle: FileSystemFileHandle): Promise<OpenDestination> {
  const real = await handle.createWritable()
  const writer = real.getWriter()
  const writable = new WritableStream<ExportWriteChunk>(
    { write: (chunk) => writer.write(chunk) },
    new CountQueuingStrategy({ highWaterMark: QUEUED_CHUNKS }),
  )
  return {
    writable,
    finish: async () => {
      await writer.close()
      return (await handle.getFile()).size
    },
    abort: () => writer.abort().catch(() => undefined),
  }
}

export async function openDestination(output: ExportOutputDestination): Promise<OpenDestination> {
  return output.kind === 'desktop-file' ? openDesktopFile(output.id) : await openFileHandle(output.handle)
}
