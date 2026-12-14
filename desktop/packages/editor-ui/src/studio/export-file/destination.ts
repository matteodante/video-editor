import type { SubtitleCue } from '@editor/host-bridge'

const CONTAINERS: Readonly<Record<string, { extension: string; mimeType: string }>> = {
  mp4: { extension: 'mp4', mimeType: 'video/mp4' },
  mov: { extension: 'mov', mimeType: 'video/quicktime' },
  webm: { extension: 'webm', mimeType: 'video/webm' },
  mkv: { extension: 'mkv', mimeType: 'video/x-matroska' },
  mp3: { extension: 'mp3', mimeType: 'audio/mpeg' },
  aac: { extension: 'aac', mimeType: 'audio/aac' },
  wav: { extension: 'wav', mimeType: 'audio/wav' },
  exr: { extension: 'exr', mimeType: 'image/x-exr' },
  png: { extension: 'png', mimeType: 'image/png' },
}

export type ExportOutputDestination = { readonly kind: 'desktop-file'; readonly id: string }

export function containerForMimeType(mimeType: string): string | null {
  const mime = mimeType.toLowerCase()
  if (mime.includes('webm')) return 'webm'
  if (mime.includes('matroska')) return 'mkv'
  if (mime.includes('quicktime') || mime.includes('mov')) return 'mov'
  if (mime.includes('audio/mpeg') || mime.includes('mp3')) return 'mp3'
  if (mime.includes('audio/wav') || mime.includes('wave')) return 'wav'
  if (mime.includes('audio/aac') || mime.includes('adts')) return 'aac'
  if (mime.includes('exr')) return 'exr'
  if (mime.includes('image/png') || mime === 'png') return 'png'
  if (mime.includes('mp4')) return 'mp4'
  return null
}

export interface ExportDestination {
  readonly output: ExportOutputDestination
  readonly label: string
  readonly nativePath: string | null
  /** Finishes the file; `sidecar`'s cues go into a subtitle file beside it. */
  commit(sidecar?: { readonly cues: readonly SubtitleCue[] }): Promise<number | null>
  discard(): Promise<void>
}

export type ExportDestinationChoice =
  | { readonly status: 'chosen'; readonly destination: ExportDestination }
  | { readonly status: 'declined' }
  | { readonly status: 'unsupported' }

export async function chooseExportDestination(request: {
  readonly container: string
  readonly baseName: string
  readonly native?: true
}): Promise<ExportDestinationChoice> {
  const container = CONTAINERS[request.container]
  if (container === undefined) return { status: 'unsupported' }
  const suggestedName = `${request.baseName}.${container.extension}`

  const pickSavePath = typeof window !== 'undefined' ? window.editorHost?.files?.pickSavePath : undefined
  if (pickSavePath === undefined) return { status: 'unsupported' }

  const chosen = await pickSavePath({
    defaultPath: suggestedName,
    filters: [{ name: container.extension.toUpperCase(), extensions: [container.extension] }],
  })
  if (chosen === null) return { status: 'declined' }
  return {
    status: 'chosen',
    destination: {
      output: { kind: 'desktop-file', id: chosen },
      label: chosen,
      nativePath: chosen,
      commit: async (sidecar) => {
        if (sidecar !== undefined) {
          const captions = window.editorHost?.captions
          if (!captions) throw new Error('Writing the subtitle file needs the desktop engine')
          await captions.writeBeside(sidecar.cues, chosen)
        }
        const stats = await window.editorHost?.files?.statPaths([chosen])
        const size = stats?.[chosen]?.size
        return typeof size === 'number' && size > 0 ? size : null
      },
      discard: () => Promise.resolve(),
    },
  }
}

export async function writeBlobToDestination(
  destination: ExportDestination,
  blob: Blob,
  signal: AbortSignal,
): Promise<number> {
  if (signal.aborted) throw new DOMException('Export cancelled', 'AbortError')
  const writeBinaryFile =
    typeof window !== 'undefined' ? window.editorHost?.files?.writeBinaryFile : undefined
  if (!writeBinaryFile) {
    throw new Error('Writing the export file requires the desktop host bridge')
  }
  const bytes = new Uint8Array(await blob.arrayBuffer())
  if (signal.aborted) throw new DOMException('Export cancelled', 'AbortError')
  const result = await writeBinaryFile(destination.output.id, bytes)
  return result.bytesWritten
}
