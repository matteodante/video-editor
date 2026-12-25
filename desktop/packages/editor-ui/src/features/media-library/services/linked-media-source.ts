import type { MediaSourceLink } from '../deps/storage'
import { writeMediaSourceLink } from '../deps/storage'
import { getDesktopBridge } from '@/studio/desktop/bridge'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('LinkedMediaSource')
const handleFilePaths = new WeakMap<FileSystemFileHandle, string>()

/**
 * Remembers the native OS file path captured from `DataTransfer.files` for a dropped
 * `FileSystemFileHandle` (Electron's `webUtils.getPathForFile` does not resolve `handle.getFile()`).
 */
export function rememberHandleFilePath(handle: FileSystemFileHandle, filePath: string): void {
  if (filePath.length > 0) {
    handleFilePaths.set(handle, filePath)
  }
}

export function getLinkedFilePath(file: File, handle?: FileSystemFileHandle): string | undefined {
  const path = getDesktopBridge()?.getPathForFile(file)
  if (path && path.length > 0) return path
  const remembered = handle ? handleFilePaths.get(handle) : undefined
  return remembered && remembered.length > 0 ? remembered : undefined
}

function buildMediaSourceLink(file: File, filePath?: string): MediaSourceLink {
  const descriptor: MediaSourceLink = {
    version: 1,
    fileName: file.name,
    fileSize: file.size,
    fileLastModified: file.lastModified,
  }
  if (filePath) {
    descriptor.filePath = filePath
  }
  return descriptor
}

export async function persistMediaSourceLink(
  mediaId: string,
  file: File,
  filePath?: string,
): Promise<void> {
  try {
    await writeMediaSourceLink(mediaId, buildMediaSourceLink(file, filePath))
  } catch (error) {
    logger.warn(`Failed to write the link descriptor for ${mediaId}:`, error)
  }
}
