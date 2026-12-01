/**
 * Media metadata store backed by the native disk workspace (`media/{id}/metadata.json`).
 *
 * Linked local files record `storageType: 'path'` with `filePath` pointing directly
 * to the original disk file (validated via `window.editorHost.files.statPaths`).
 */

import type { MediaMetadata } from '@/types/storage'
import { createLogger } from '@/shared/logging/logger'
import { getHostBridge } from '@/studio/desktop/bridge'
import { mapWithConcurrency } from '@/shared/utils/async-utils'
import { getEditorExtensions } from '@/extensions'

import { requireWorkspaceRoot, type WorkspaceRoot } from './root'
import {
  listDirectory,
  readJson,
  removeEntry,
  writeJsonAtomic,
  WorkspaceFileCorruptError,
} from './fs-primitives'
import { MEDIA_DIR, mediaMetadataPath } from './paths'
import { hasMediaSource } from './media-source'

const logger = createLogger('WorkspaceFS:Media')

export type MediaHandleValidation =
  | { kind: 'ok' }
  | { kind: 'no-handle' }
  | { kind: 'permission' }
  | { kind: 'missing' }
  | { kind: 'changed'; currentSize: number; currentMtime: number }

export async function validateMediaHandle(mediaId: string): Promise<MediaHandleValidation> {
  const media = await getMedia(mediaId)
  if (!media) return { kind: 'missing' }

  if (media.storageType === 'workspace') {
    return (await hasMediaSource(mediaId)) ? { kind: 'ok' } : { kind: 'missing' }
  }

  if (!media.filePath) {
    return { kind: 'no-handle' }
  }

  const files = getHostBridge()?.files
  if (!files) return { kind: 'no-handle' }

  try {
    const stats = await files.statPaths([media.filePath])
    const info = stats[media.filePath]
    if (!info) return { kind: 'missing' }
    if (typeof media.fileSize === 'number' && info.size !== media.fileSize) {
      return {
        kind: 'changed',
        currentSize: info.size,
        currentMtime: info.mtimeMs,
      }
    }
    return { kind: 'ok' }
  } catch (error) {
    logger.warn(`validateMediaHandle(${mediaId}) failed`, error)
    return { kind: 'missing' }
  }
}

const METADATA_READ_CONCURRENCY = 8

type MediaReadResult =
  | { kind: 'ok'; media: MediaMetadata }
  | { kind: 'skip' }
  | { kind: 'error'; error: unknown }

async function readAllSerializedMedia(
  root: WorkspaceRoot,
  context: string,
): Promise<MediaMetadata[]> {
  const dirs = await listDirectory(root, [MEDIA_DIR])
  const directories = dirs.filter((entry) => entry.kind === 'directory')
  const results = await mapWithConcurrency(
    directories,
    METADATA_READ_CONCURRENCY,
    async (entry): Promise<MediaReadResult> => {
      try {
        const media = await readJson<MediaMetadata>(root, mediaMetadataPath(entry.name))
        if (!media) return { kind: 'skip' }
        return { kind: 'ok', media }
      } catch (error) {
        if (error instanceof WorkspaceFileCorruptError) {
          logger.warn(`${context}: skipping corrupt metadata.json for ${entry.name}`, error)
          return { kind: 'skip' }
        }
        return { kind: 'error', error }
      }
    },
  )
  const items: MediaMetadata[] = []
  for (const result of results) {
    if (!result) continue
    if (result.kind === 'error') throw result.error
    if (result.kind === 'ok') items.push(result.media)
  }
  return items
}

export async function getAllMedia(): Promise<MediaMetadata[]> {
  const root = requireWorkspaceRoot()
  try {
    return await readAllSerializedMedia(root, 'getAllMedia')
  } catch (error) {
    logger.error('getAllMedia failed', error)
    throw new Error('Failed to load media from workspace')
  }
}

export async function getAllMediaMetadata(): Promise<MediaMetadata[]> {
  const root = requireWorkspaceRoot()
  try {
    return await readAllSerializedMedia(root, 'getAllMediaMetadata')
  } catch (error) {
    logger.error('getAllMediaMetadata failed', error)
    throw new Error('Failed to load media metadata from workspace')
  }
}

export async function getMedia(id: string): Promise<MediaMetadata | undefined> {
  const root = requireWorkspaceRoot()
  try {
    const media = await readJson<MediaMetadata>(root, mediaMetadataPath(id))
    return media ?? undefined
  } catch (error) {
    logger.error(`getMedia(${id}) failed`, error)
    throw new Error(`Failed to load media: ${id}`)
  }
}

export async function createMedia(media: MediaMetadata): Promise<MediaMetadata> {
  const root = requireWorkspaceRoot()
  try {
    const existing = await readJson<MediaMetadata>(root, mediaMetadataPath(media.id))
    if (existing) {
      throw new Error(`Media already exists: ${media.id}`)
    }
    const { fileHandle: _ignored, ...serializable } = media
    await writeJsonAtomic(root, mediaMetadataPath(media.id), serializable)
    return media
  } catch (error) {
    logger.error('createMedia failed', error)
    throw error
  }
}

export async function updateMedia(
  id: string,
  updates: Partial<MediaMetadata>,
): Promise<MediaMetadata> {
  const root = requireWorkspaceRoot()
  try {
    const existing = await readJson<MediaMetadata>(root, mediaMetadataPath(id))
    if (!existing) {
      throw new Error(`Media not found: ${id}`)
    }
    const { fileHandle: _ignored, ...serializableUpdates } = updates
    const updated: MediaMetadata = {
      ...existing,
      ...serializableUpdates,
      id,
    }
    await writeJsonAtomic(root, mediaMetadataPath(id), updated)
    return updated
  } catch (error) {
    logger.error(`updateMedia(${id}) failed`, error)
    throw error
  }
}

export async function deleteMedia(id: string): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    const removeExt = getEditorExtensions().mediaLifecycle?.removeMediaFolder
    if (removeExt) {
      await removeExt(root, id)
    } else {
      await removeEntry(root, [MEDIA_DIR, id], { recursive: true })
    }
  } catch (error) {
    logger.error(`deleteMedia(${id}) failed`, error)
    throw new Error(`Failed to delete media: ${id}`)
  }
}
