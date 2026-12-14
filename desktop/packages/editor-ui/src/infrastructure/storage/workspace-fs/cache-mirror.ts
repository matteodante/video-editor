import { createLogger } from '@/shared/logging/logger'

import { getWorkspaceRoot, requireWorkspaceRoot } from './root'
import { readBlob, removeEntry, writeBlob } from './fs-primitives'
import { blobToArrayBuffer } from './blob-utils'

const logger = createLogger('WorkspaceFS:CacheMirror')

export async function writeWorkspaceBlob(segments: string[], blob: Blob): Promise<void> {
  const root = requireWorkspaceRoot()
  const bytes = new Uint8Array(await blobToArrayBuffer(blob))
  await writeBlob(root, segments, bytes)
}

export async function readWorkspaceBlob(segments: string[]): Promise<Blob | null> {
  const root = getWorkspaceRoot()
  if (!root) return null
  try {
    return await readBlob(root, segments)
  } catch (error) {
    logger.warn(`readWorkspaceBlob(${segments.join('/')}) failed`, error)
    return null
  }
}

export async function removeWorkspaceCacheEntry(
  segments: string[],
  options: { recursive?: boolean } = {},
): Promise<void> {
  const root = getWorkspaceRoot()
  if (!root) return
  try {
    await removeEntry(root, segments, options)
  } catch (error) {
    logger.warn(`removeWorkspaceCacheEntry(${segments.join('/')}) failed`, error)
  }
}
