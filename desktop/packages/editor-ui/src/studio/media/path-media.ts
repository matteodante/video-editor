import type { MediaMetadata } from '@/types/storage'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { blobUrlManager } from '@/infrastructure/browser/blob-url-manager'
import { createLogger } from '@/shared/logging/logger'
import { getHostBridge } from '@/studio/desktop/bridge'

const logger = createLogger('PathMedia')

let installed = false

interface PathMediaFile {
  readonly path: string
  readonly url: string
}

export interface PathMediaRecord {
  readonly id: string
  readonly filePath: string
}

async function describePaths(paths: readonly string[]): Promise<readonly PathMediaFile[]> {
  const files = getHostBridge()?.files
  if (!files) return []
  const stats = await files.statPaths(paths)
  const described: PathMediaFile[] = []
  for (const targetPath of paths) {
    const info = stats[targetPath]
    if (!info) continue
    const url = await files.mediaUrl(info.path)
    described.push({ path: targetPath, url })
  }
  return described
}

function pathRecordsOf(items: readonly MediaMetadata[]): PathMediaRecord[] {
  const records: PathMediaRecord[] = []
  for (const item of items) {
    if (item.storageType !== 'path') continue
    if (typeof item.filePath !== 'string' || item.filePath.length === 0) continue
    records.push({ id: item.id, filePath: item.filePath })
  }
  return records
}

async function registerPathRecords(
  records: readonly PathMediaRecord[],
): Promise<{ files: number; urls: number }> {
  const pending = records.filter((record) => !blobUrlManager.has(record.id))
  if (!getHostBridge()?.files || pending.length === 0) return { files: 0, urls: 0 }

  const files = [...new Set(pending.map((record) => record.filePath))]
  let entries: readonly PathMediaFile[] = []
  try {
    entries = await describePaths(files)
  } catch (error) {
    logger.warn('Describing path media records failed; trying each file individually:', error)
    const settled = await Promise.all(
      files.map(async (file) => {
        try {
          const [entry] = await describePaths([file])
          return entry ?? null
        } catch (fileError) {
          logger.warn(`Describing ${file} failed:`, fileError)
          return null
        }
      }),
    )
    entries = settled.filter((entry): entry is PathMediaFile => entry !== null)
  }

  const urlByPath = new Map<string, string>()
  for (const entry of entries) {
    urlByPath.set(entry.path, entry.url)
  }

  let urls = 0
  for (const record of pending) {
    const url = urlByPath.get(record.filePath)
    if (!url) continue
    blobUrlManager.registerUrl(record.id, url)
    useMediaLibraryStore.getState().markMediaHealthy(record.id)
    urls += 1
  }
  return { files: files.length, urls }
}

export async function pathMediaUrl(record: PathMediaRecord): Promise<string | null> {
  if (!blobUrlManager.has(record.id)) await registerPathRecords([record])
  return blobUrlManager.get(record.id) ?? null
}

export function installPathMediaRegistry(): void {
  if (installed) return
  let currentSignature: string | null = null
  const restore = (items: readonly MediaMetadata[]): void => {
    const pending = pathRecordsOf(items).filter((record) => !blobUrlManager.has(record.id))
    const signature = pending.map((record) => `${record.id}\u0000${record.filePath}`).join('\n')
    if (signature === currentSignature) return
    currentSignature = signature
    if (pending.length === 0) return
    void registerPathRecords(pending).then((result) => {
      if (result.urls === 0) currentSignature = null
      else logger.info(`Re-registered ${result.urls} path media for playback`)
    })
  }
  useMediaLibraryStore.subscribe((state) => restore(state.mediaItems))
  restore(useMediaLibraryStore.getState().mediaItems)
  installed = true
}
