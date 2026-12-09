import { createLogger } from '@/shared/logging/logger'

import { requireWorkspaceRoot, type WorkspaceRoot } from './root'
import { listDirectory, readBlob, writeBlob, writeJsonAtomic } from './fs-primitives'
import { mediaDir, mediaSourceByFileName, mediaSourceLinkPath } from './paths'

const logger = createLogger('WorkspaceFS:MediaSource')

const NON_SOURCE_NAMES = new Set([
  'metadata.json',
  'thumbnail.jpg',
  'thumbnail.meta.json',
  'source.link.json',
  'cache',
])

export interface MediaSourceLink {
  version: 1
  fileName: string
  fileSize: number
  fileLastModified: number
  filePath?: string
}

async function findSourceSegments(
  root: WorkspaceRoot,
  mediaId: string,
): Promise<string[] | null> {
  const entries = await listDirectory(root, mediaDir(mediaId))
  for (const entry of entries) {
    if (entry.kind !== 'file') continue
    if (NON_SOURCE_NAMES.has(entry.name)) continue
    return [...mediaDir(mediaId), entry.name]
  }
  return null
}

export async function readMediaSource(mediaId: string): Promise<Blob | null> {
  const root = requireWorkspaceRoot()
  try {
    const segments = await findSourceSegments(root, mediaId)
    if (!segments) return null
    return await readBlob(root, segments)
  } catch (error) {
    logger.warn(`readMediaSource(${mediaId}) failed`, error)
    return null
  }
}

export async function hasMediaSource(mediaId: string): Promise<boolean> {
  const root = requireWorkspaceRoot()
  const segments = await findSourceSegments(root, mediaId)
  return segments !== null
}

export async function writeMediaSource(
  mediaId: string,
  blob: Blob,
  fileName: string | undefined,
  options?: { strict?: boolean },
): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    if (await findSourceSegments(root, mediaId)) return

    const path = mediaSourceByFileName(mediaId, fileName ?? 'source.bin')
    await writeBlob(root, path, blob)
    logger.info(
      `Wrote media source to workspace: ${mediaId} (${path[path.length - 1]}, ${blob.size} bytes)`,
    )
  } catch (error) {
    logger.warn(`writeMediaSource(${mediaId}) failed`, error)
    if (options?.strict) throw error
  }
}

export async function writeMediaSourceLink(
  mediaId: string,
  descriptor: MediaSourceLink,
): Promise<void> {
  const root = requireWorkspaceRoot()
  await writeJsonAtomic(root, mediaSourceLinkPath(mediaId), descriptor)
  logger.info(
    `Wrote media link descriptor: ${mediaId} (${descriptor.fileName}, ${descriptor.fileSize} bytes)`,
  )
}
