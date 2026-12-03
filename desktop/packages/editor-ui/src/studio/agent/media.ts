import type { MediaMetadata } from '@/types/storage'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import {
  mediaLibraryService,
  type LinkedPathSource,
} from '@/features/media-library/services/media-library-service'
import { blobUrlManager } from '@/_legacy/infrastructure/browser/blob-url-manager'
import { createLogger } from '@/shared/logging/logger'
import { getDesktopBridge, getHostBridge, type DesktopBridge } from '@/studio/desktop/bridge'
import { studioError, type StudioError } from '../sdk/errors'
import type { MediaImportOptions, MediaInfo, Studio } from '../sdk/types'

const logger = createLogger('AgentMedia')

let installed = false

export interface AgentMediaPathFile {
  readonly path: string
  readonly name: string
  readonly size: number
  readonly lastModified: number
  readonly url: string
}

export interface AgentMediaPathsBridge {
  describe(paths: readonly string[]): Promise<readonly AgentMediaPathFile[]>
  allow(folders: readonly string[]): Promise<readonly string[]>
}

export interface PathMediaRecord {
  readonly id: string
  readonly filePath: string
}

export interface MediaPathEnvironment {
  bridge(): AgentMediaPathsBridge | undefined
  currentProjectId(): string | null
  importHandles(
    items: readonly FileSystemFileHandle[],
    options?: MediaImportOptions,
  ): Promise<MediaInfo[]>
  importLinkedPaths(
    sources: readonly LinkedPathSource[],
    projectId: string,
  ): Promise<MediaMetadata[]>
  showInLibrary(records: readonly MediaMetadata[]): void
  registerUrl(mediaId: string, url: string): void
  hasUrl(mediaId: string): boolean
  markHealthy(mediaId: string): void
  info(mediaId: string): MediaInfo | null
}

export type PathRegistrationEnvironment = Pick<
  MediaPathEnvironment,
  'bridge' | 'registerUrl' | 'hasUrl' | 'markHealthy'
>

function failureMessage(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error)
  // Electron prefixes a rejected `ipcRenderer.invoke` with the channel and an
  // `Error: `; the agent needs the shell's own sentence, not the wrapper.
  return raw
    .replace(/^Error invoking remote method '[^']*':\s*/, '')
    .replace(/^(?:Error:\s*)+/, '')
}

function importError(
  code: 'UNSUPPORTED' | 'INVALID_ARGUMENT' | 'MEDIA_UNAVAILABLE' | 'INTERNAL',
  message: string,
  hint?: string,
): StudioError {
  return studioError({ code, method: 'media.import', message, ...(hint ? { hint } : {}) })
}

export async function importNamedPaths(
  paths: readonly string[],
  options: MediaImportOptions | undefined,
  environment: Pick<
    MediaPathEnvironment,
    | 'bridge'
    | 'currentProjectId'
    | 'importLinkedPaths'
    | 'showInLibrary'
    | 'registerUrl'
    | 'info'
  >,
): Promise<MediaInfo[]> {
  if (options?.storageMode === 'copy') {
    throw importError(
      'UNSUPPORTED',
      'a file named by its path is linked, never copied: its bytes stay where they are',
      'Pass no storageMode, or "link". To copy a file into the workspace, import it as a FileSystemFileHandle.',
    )
  }

  const bridge = environment.bridge()
  if (!bridge) {
    throw importError(
      'UNSUPPORTED',
      'importing by path needs the desktop app: this page has no window.dronecleanDesktop.mediaPaths',
      'In a browser, pass FileSystemFileHandles: studio.media.import([handle]).',
    )
  }

  const projectId = environment.currentProjectId()
  if (!projectId) {
    throw importError(
      'UNSUPPORTED',
      'no project is open, so the media library has nothing to import into',
      'Open the project first with studio.project.open(id); after studio.project.create, pass the id it returned.',
    )
  }

  const unique = [...new Set(paths)]
  let described: readonly AgentMediaPathFile[]
  try {
    described = await bridge.describe(unique)
  } catch (error) {
    throw importError(
      'MEDIA_UNAVAILABLE',
      `the desktop app could not open the media: ${failureMessage(error)}`,
      'Pass absolute paths of video, audio or image files that exist on this computer.',
    )
  }

  let records: MediaMetadata[]
  try {
    records = await environment.importLinkedPaths(described, projectId)
  } catch (error) {
    throw importError(
      'MEDIA_UNAVAILABLE',
      `the import failed: ${failureMessage(error)}`,
      'Check that the files are readable video, audio or images; nothing was imported.',
    )
  }
  if (records.length !== described.length) {
    throw importError(
      'INTERNAL',
      `the library answered ${records.length} records for ${described.length} files`,
    )
  }

  described.forEach((file, index) => {
    const record = records[index]
    if (record) environment.registerUrl(record.id, file.url)
  })
  environment.showInLibrary(records)

  return records.map((record) => {
    const info = environment.info(record.id)
    if (!info) {
      throw importError(
        'INTERNAL',
        `the imported record ${record.id} is not in the media library`,
      )
    }
    return info
  })
}

export function folderOfPath(filePath: string): string | null {
  const cut = Math.max(filePath.lastIndexOf('/'), filePath.lastIndexOf('\\'))
  if (cut <= 0) return null
  const folder = filePath.slice(0, cut)
  return folder.endsWith(':') ? `${folder}${filePath[cut]}` : folder
}

export function pathRecordsOf(items: readonly MediaMetadata[]): PathMediaRecord[] {
  const records: PathMediaRecord[] = []
  for (const item of items) {
    if (item.storageType !== 'path') continue
    if (typeof item.filePath !== 'string' || item.filePath.length === 0) continue
    records.push({ id: item.id, filePath: item.filePath })
  }
  return records
}

export async function registerPathRecords(
  records: readonly PathMediaRecord[],
  environment: PathRegistrationEnvironment,
): Promise<{ folders: number; files: number; urls: number }> {
  const pending = records.filter((record) => !environment.hasUrl(record.id))
  const bridge = environment.bridge()
  if (!bridge || pending.length === 0) return { folders: 0, files: 0, urls: 0 }

  const folders = [...new Set(pending.map((record) => folderOfPath(record.filePath)))]
    .filter((folder): folder is string => folder !== null)
  try {
    if (folders.length > 0) await bridge.allow(folders)
  } catch (error) {
    logger.warn('Allowing the path records’ folders failed:', error)
  }

  const files = [...new Set(pending.map((record) => record.filePath))]
  let entries: readonly AgentMediaPathFile[] = []
  try {
    entries = await bridge.describe(files)
  } catch (error) {
    logger.warn('Describing the path records failed; trying each file on its own:', error)
    const settled = await Promise.all(
      files.map(async (file) => {
        try {
          const [entry] = await bridge.describe([file])
          return entry ?? null
        } catch (fileError) {
          logger.warn(`Describing ${file} failed:`, fileError)
          return null
        }
      }),
    )
    entries = settled.filter((entry): entry is AgentMediaPathFile => entry !== null)
  }
  const urlByPath = new Map<string, string>()
  for (const entry of entries) {
    urlByPath.set(entry.path, entry.url)
  }

  let urls = 0
  for (const record of pending) {
    const url = urlByPath.get(record.filePath)
    if (!url) continue
    environment.registerUrl(record.id, url)
    environment.markHealthy(record.id)
    urls++
  }
  return { folders: folders.length, files: files.length, urls }
}

export async function pathMediaUrl(record: PathMediaRecord): Promise<string | null> {
  const environment = createDefaultEnvironment(() =>
    Promise.reject(new Error('pathMediaUrl imports nothing')),
  )
  if (!environment.hasUrl(record.id)) await registerPathRecords([record], environment)
  return blobUrlManager.get(record.id) ?? null
}

function currentStudio(): Studio {
  const page = globalThis as { studio?: Studio }
  if (!page.studio) {
    throw new Error('installAgentMedia needs window.studio: call it after installStudio()')
  }
  return page.studio
}

function withRecords(
  items: readonly MediaMetadata[],
  records: readonly MediaMetadata[],
): MediaMetadata[] {
  const imported = new Map(records.map((record) => [record.id, record]))
  const merged = items.map((item) => imported.get(item.id) ?? item)
  for (const record of records) {
    if (!items.some((item) => item.id === record.id)) merged.unshift(record)
  }
  return merged
}

function createDefaultEnvironment(
  importHandles: MediaPathEnvironment['importHandles'],
): MediaPathEnvironment {
  return {
    bridge() {
      const bridge = getDesktopBridge() as
        | (DesktopBridge & { readonly mediaPaths?: AgentMediaPathsBridge })
        | undefined
      if (bridge?.mediaPaths) return bridge.mediaPaths
      const files = getHostBridge()?.files
      if (!files) return undefined
      return {
        async allow(folders) {
          return [...folders]
        },
        async describe(paths) {
          const stats = await files.statPaths(paths)
          const described: AgentMediaPathFile[] = []
          for (const targetPath of paths) {
            const info = stats[targetPath]
            if (!info) continue
            const url = await files.mediaUrl(info.path)
            described.push({
              path: info.path,
              name: info.name,
              size: info.size,
              lastModified: info.mtimeMs,
              url,
            })
          }
          return described
        },
      }
    },
    currentProjectId() {
      return useMediaLibraryStore.getState().currentProjectId ?? null
    },
    importHandles,
    importLinkedPaths(sources, projectId) {
      return mediaLibraryService.importLinkedPaths(sources, projectId)
    },
    showInLibrary(records) {
      useMediaLibraryStore.setState((state) => ({
        mediaItems: withRecords(state.mediaItems, records),
        error: null,
        errorLink: null,
      }))
    },
    registerUrl(mediaId, url) {
      blobUrlManager.registerUrl(mediaId, url)
    },
    hasUrl(mediaId) {
      return blobUrlManager.has(mediaId)
    },
    markHealthy(mediaId) {
      useMediaLibraryStore.getState().markMediaHealthy(mediaId)
    },
    info(mediaId) {
      return (globalThis as { studio?: Studio }).studio?.media.get(mediaId) ?? null
    },
  }
}

export function installAgentMedia(): void {
  if (installed) return
  const studio = currentStudio()
  const originalImport = studio.media.import.bind(studio.media)
  const environment = createDefaultEnvironment((items, options) =>
    originalImport(items as FileSystemFileHandle[], options),
  )

  studio.media.import = (items: FileSystemFileHandle[], options?: MediaImportOptions) =>
    importMediaPaths(items as unknown, options, environment)

  let currentSignature: string | null = null
  const restore = (items: readonly MediaMetadata[]): void => {
    const pending = pathRecordsOf(items).filter((record) => !environment.hasUrl(record.id))
    const signature = pending.map((record) => `${record.id}\u0000${record.filePath}`).join('\n')
    if (signature === currentSignature) return
    currentSignature = signature
    if (pending.length === 0) return
    void registerPathRecords(pending, environment).then((result) => {
      if (result.urls === 0) currentSignature = null
      else logger.info(`Re-registered ${result.urls} path media for playback`)
    })
  }
  useMediaLibraryStore.subscribe((state) => restore(state.mediaItems))
  restore(useMediaLibraryStore.getState().mediaItems)
  installed = true
}

export async function importMediaPaths(
  items: unknown,
  options: MediaImportOptions | undefined,
  environment: MediaPathEnvironment,
): Promise<MediaInfo[]> {
  if (!Array.isArray(items)) {
    return environment.importHandles(items as FileSystemFileHandle[], options)
  }
  const handles = items.filter((item): item is FileSystemFileHandle => typeof item !== 'string')
  const paths = items.filter((item): item is string => typeof item === 'string')
  if (paths.length === 0) return environment.importHandles(handles, options)

  const imported = await importNamedPaths(paths, options, environment)
  if (handles.length === 0) return imported
  return [...(await environment.importHandles(handles, options)), ...imported]
}
