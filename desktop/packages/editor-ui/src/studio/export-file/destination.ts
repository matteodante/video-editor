import type { SubtitleCue } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import { serializeSrt } from '@/shared/utils/subtitles'
import { getDesktopBridge } from '@/studio/desktop/bridge'
import { openDestination, type ExportOutputDestination } from './writable'
import type { ExportFileBridge } from './wire'

const CONTAINERS: Readonly<Record<string, { extension: string; mimeType: string }>> = {
  mp4: { extension: 'mp4', mimeType: 'video/mp4' },
  mov: { extension: 'mov', mimeType: 'video/quicktime' },
  webm: { extension: 'webm', mimeType: 'video/webm' },
  mkv: { extension: 'mkv', mimeType: 'video/x-matroska' },
  mp3: { extension: 'mp3', mimeType: 'audio/mpeg' },
  aac: { extension: 'aac', mimeType: 'audio/aac' },
  wav: { extension: 'wav', mimeType: 'audio/wav' },
}

export function containerForMimeType(mimeType: string): string | null {
  const mime = mimeType.toLowerCase()
  if (mime.includes('webm')) return 'webm'
  if (mime.includes('matroska')) return 'mkv'
  if (mime.includes('quicktime') || mime.includes('mov')) return 'mov'
  if (mime.includes('audio/mpeg') || mime.includes('mp3')) return 'mp3'
  if (mime.includes('audio/wav') || mime.includes('wave')) return 'wav'
  if (mime.includes('audio/aac') || mime.includes('adts')) return 'aac'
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

function exportFileBridge(): ExportFileBridge | undefined {
  const bridge = getDesktopBridge() as { readonly exportFile?: ExportFileBridge } | undefined
  return bridge?.exportFile
}

export async function chooseExportDestination(request: {
  readonly container: string
  readonly baseName: string
  readonly native?: true
}): Promise<ExportDestinationChoice> {
  const container = CONTAINERS[request.container]
  if (container === undefined) return { status: 'unsupported' }
  const suggestedName = `${request.baseName}.${container.extension}`

  const pickSavePath = typeof window !== 'undefined' ? window.editorHost?.files?.pickSavePath : undefined
  if (pickSavePath !== undefined) {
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
          return stats?.[chosen]?.size ?? null
        },
        discard: () => Promise.resolve(),
      },
    }
  }

  const shell = exportFileBridge()
  if (shell !== undefined) return chooseInDesktopShell(shell, suggestedName, container.extension, request.native)
  if (request.native === true) return { status: 'unsupported' }
  if (typeof window !== 'undefined' && typeof window.showSaveFilePicker === 'function') {
    return chooseWithSavePicker(suggestedName, container)
  }
  return { status: 'unsupported' }
}

async function chooseInDesktopShell(
  shell: ExportFileBridge,
  suggestedName: string,
  extension: string,
  native: true | undefined,
): Promise<ExportDestinationChoice> {
  const answer = await shell.choose({
    suggestedName,
    extension,
    title: i18n.t('export.dialog.titleSettings', { defaultValue: 'Export' }),
    ...(native === true ? { native } : {}) })
  if (!answer.ok) throw new Error(answer.message)
  if (answer.value === null) return { status: 'declined' }
  const { id, path } = answer.value
  return {
    status: 'chosen',
    destination: {
      output: { kind: 'desktop-file', id },
      label: path,
      nativePath: native === true ? path : null,
      commit: async (sidecar) => {
        const committed = await shell.commit({
          id,
          ...(sidecar !== undefined ? { sidecar: { content: serializeSrt(sidecar.cues) } } : {}),
        })
        if (!committed.ok) throw new Error(committed.message)
        return committed.value.size
      },
      discard: async () => {
        await shell.discard({ id }).catch(() => undefined)
      },
    },
  }
}

async function chooseWithSavePicker(
  suggestedName: string,
  container: { extension: string; mimeType: string },
): Promise<ExportDestinationChoice> {
  let handle: FileSystemFileHandle
  try {
    handle = await window.showSaveFilePicker({
      suggestedName,
      types: [{ accept: { [container.mimeType]: [`.${container.extension}`] } }],
    })
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return { status: 'declined' }
    throw error
  }
  return {
    status: 'chosen',
    destination: {
      output: { kind: 'file-handle', handle },
      label: handle.name,
      nativePath: null,
      commit: (sidecar) => {
        if (sidecar !== undefined) {
          downloadText(`${handle.name.replace(/\.[^.]+$/, '')}.srt`, serializeSrt(sidecar.cues))
        }
        return Promise.resolve(null)
      },
      discard: () => Promise.resolve(),
    },
  }
}

const COPY_PIECE_BYTES = 4 * 1024 * 1024

export async function writeBlobToDestination(
  destination: ExportDestination,
  blob: Blob,
  signal: AbortSignal,
): Promise<number> {
  const open = await openDestination(destination.output)
  const writer = open.writable.getWriter()
  try {
    for (let position = 0; position < blob.size; position += COPY_PIECE_BYTES) {
      if (signal.aborted) throw new DOMException('Export cancelled', 'AbortError')
      await writer.ready
      const data = new Uint8Array(await blob.slice(position, position + COPY_PIECE_BYTES).arrayBuffer())
      await writer.write({ type: 'write', data, position })
    }
    await writer.close()
    return await open.finish()
  } catch (error) {
    await open.abort()
    throw error
  }
}

function downloadText(fileName: string, content: string): void {
  const url = URL.createObjectURL(new Blob([content], { type: 'text/plain;charset=utf-8' }))
  const link = document.createElement('a')
  link.href = url
  link.download = fileName
  document.body.appendChild(link)
  link.click()
  document.body.removeChild(link)
  requestIdleCallback(() => URL.revokeObjectURL(url))
}
