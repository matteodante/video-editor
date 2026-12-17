import { mediaCacheDir, mediaSourceByFileName } from '@/infrastructure/storage/workspace-fs/paths'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { i18n } from '@/i18n'
import { createLogger } from '@/shared/logging/logger'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import type { MediaMetadata } from '@/types/storage'

const logger = createLogger('EngineSource')
/** The largest file copied to disk for the engine when the editor holds only its bytes (a file handle, OPFS). */
const MAX_COPIED_SOURCE_BYTES = 1024 ** 3

export type EngineJob = 'transcription' | 'beats' | 'scenes'

/** The file the engine opens, and how to remove it when it is a copy made for this job. */
interface EngineSource {
  absPath: string
  release(): Promise<void>
}

function isAbsolutePath(path: string): boolean {
  return path.startsWith('/') || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith('\\\\')
}

/**
 * The absolute path the engine opens for a job. Linked files (`path`) and workspace copies (`workspace`) open where they
 * are; for a file the editor holds only as bytes (`handle`, `opfs`), the desktop file path when Electron knows it,
 * else a copy written to the media's workspace cache and removed after the job.
 */
export async function resolveEngineSource(
  media: MediaMetadata,
  job: EngineJob,
  readFile: () => Promise<Blob | null>,
): Promise<EngineSource> {
  const host = window.editorHost
  const release = async () => {}
  if (media.storageType === 'path' || media.storageType === 'workspace') {
    const mapped =
      buildProjectMediaMap([media], getWorkspaceRoot())[media.id] ??
      (media.storageType === 'workspace'
        ? mediaSourceByFileName(media.id, media.fileName).join('/')
        : undefined)
    if (!mapped) throw new Error(i18n.t('transcription.errors.noFilePath', { file: media.fileName }))
    if (isAbsolutePath(mapped)) return { absPath: mapped, release }
    if (!host?.workspace) throw new Error(i18n.t('transcription.errors.noEngine'))
    return { absPath: await host.workspace.resolvePath(mapped), release }
  }

  const blob = await readFile()
  if (!blob) throw new Error(i18n.t('transcription.errors.unreadable', { file: media.fileName }))
  const linkedPath = blob instanceof File ? host?.files?.getPathForFile(blob) : undefined
  if (linkedPath) return { absPath: linkedPath, release }

  const workspace = host?.workspace
  if (!workspace) throw new Error(i18n.t('transcription.errors.noEngine'))
  if (blob.size > MAX_COPIED_SOURCE_BYTES) {
    throw new Error(i18n.t('transcription.errors.tooLargeToCopy', { file: media.fileName }))
  }
  const extension = /\.[A-Za-z0-9]{1,8}$/.exec(media.fileName)?.[0] ?? ''
  const relPath = [...mediaCacheDir(media.id), `${job}-source${extension}`].join('/')
  await workspace.writeBytes(relPath, new Uint8Array(await blob.arrayBuffer()))
  return {
    absPath: await workspace.resolvePath(relPath),
    release: () =>
      workspace.remove(relPath).catch((error: unknown) => {
        logger.warn('Could not remove the copy made for the engine', { mediaId: media.id, job, error })
      }),
  }
}
