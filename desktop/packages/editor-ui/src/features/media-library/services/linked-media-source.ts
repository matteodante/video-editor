import type { MediaSourceLink } from '../deps/storage'
import { writeMediaSourceLink } from '../deps/storage'
import { getDesktopBridge } from '@/studio/desktop/bridge'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('LinkedMediaSource')

export function getLinkedFilePath(file: File): string | undefined {
  const path = getDesktopBridge()?.getPathForFile(file)
  return path && path.length > 0 ? path : undefined
}

export function buildMediaSourceLink(file: File, filePath?: string): MediaSourceLink {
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
