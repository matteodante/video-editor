import type { MediaMetadata } from '@/types/storage'
import { mediaSourceByFileName } from '@/_legacy/infrastructure/storage/workspace-fs/paths'

/**
 * Builds the `mediaId -> native path` map sent to Rust `editor-bridge` and embedded
 * in saved `project.json` so preview, offline/relink, and CLI `editor render`/`export`
 * resolve local files directly from disk.
 */
export function buildProjectMediaMap(
  mediaItems: readonly MediaMetadata[],
  workspaceRoot: string | null,
  existingMedia?: Record<string, string>,
): Record<string, string> {
  const media: Record<string, string> = existingMedia ? { ...existingMedia } : {}
  const cleanRoot = workspaceRoot ? workspaceRoot.replace(/[/\\]+$/, '') : null
  for (const item of mediaItems) {
    if (item.storageType === 'path' && item.filePath) {
      media[item.id] = item.filePath
    } else if (item.storageType === 'workspace' && cleanRoot) {
      media[item.id] = `${cleanRoot}/${mediaSourceByFileName(item.id, item.fileName).join('/')}`
    }
  }
  return media
}
