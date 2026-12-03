import { createLogger } from '@/shared/logging/logger'

import { getWorkspaceRoot } from './root'
import { exists, readBlob, removeEntry, writeBlob, writeJsonAtomic } from './fs-primitives'
import { blobToArrayBuffer } from './blob-utils'

const logger = createLogger('WorkspaceFS:CacheMirror')

export async function mirrorBlobToWorkspace(segments: string[], blob: Blob): Promise<void> {
  const root = getWorkspaceRoot()
  if (!root) return
  try {
    if (await exists(root, segments)) return
    const bytes = new Uint8Array(await blobToArrayBuffer(blob))
    await writeBlob(root, segments, bytes)
  } catch (error) {
    logger.warn(`mirrorBlobToWorkspace(${segments.join('/')}) failed`, error)
  }
}

export async function mirrorBytesToWorkspace(
  segments: string[],
  bytes: ArrayBuffer | Uint8Array,
): Promise<void> {
  const root = getWorkspaceRoot()
  if (!root) return
  try {
    if (await exists(root, segments)) return
    const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)
    await writeBlob(root, segments, u8)
  } catch (error) {
    logger.warn(`mirrorBytesToWorkspace(${segments.join('/')}) failed`, error)
  }
}

export async function mirrorJsonToWorkspace(segments: string[], data: unknown): Promise<void> {
  const root = getWorkspaceRoot()
  if (!root) return
  try {
    await writeJsonAtomic(root, segments, data)
  } catch (error) {
    logger.warn(`mirrorJsonToWorkspace(${segments.join('/')}) failed`, error)
  }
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
