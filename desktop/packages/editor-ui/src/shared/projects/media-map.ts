import type { MediaMetadata } from '@/types/storage'
import { mediaSourceByFileName } from '@/_legacy/infrastructure/storage/workspace-fs/paths'

interface ShadowPieceLike {
  jobId?: unknown
  path?: unknown
}

interface ItemWithShadowLike {
  shadowRemoval?: {
    pieces?: unknown
  } | null
}

export function collectShadowPiecePaths(items: readonly unknown[]): ShadowPieceLike[] {
  const out: ShadowPieceLike[] = []
  for (const raw of items) {
    if (!raw || typeof raw !== 'object') continue
    const pieces = (raw as ItemWithShadowLike).shadowRemoval?.pieces
    if (!Array.isArray(pieces)) continue
    for (const piece of pieces) {
      if (piece && typeof piece === 'object') {
        out.push(piece as ShadowPieceLike)
      }
    }
  }
  return out
}

/**
 * Builds the `mediaId -> native path` map sent to Rust `editor-bridge` and embedded
 * in saved `project.json` so preview, offline/relink, and CLI `editor render`/`export`
 * resolve local files directly from disk, including workspace-stored shadow pieces for
 * path-linked clips.
 */
export function buildProjectMediaMap(
  mediaItems: readonly MediaMetadata[],
  workspaceRoot: string | null,
  existingMedia?: Record<string, string>,
  timelineItems?: readonly unknown[],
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
  if (cleanRoot && timelineItems && timelineItems.length > 0) {
    for (const piece of collectShadowPiecePaths(timelineItems)) {
      const rawPath = typeof piece.path === 'string' ? piece.path.replace(/^[/\\]+/, '') : ''
      if (!rawPath || rawPath.split(/[/\\]/).includes('..')) continue
      const abs = `${cleanRoot}/${rawPath}`
      if (!(rawPath in media)) {
        media[rawPath] = abs
      }
      if (typeof piece.jobId === 'string' && piece.jobId && !(piece.jobId in media)) {
        media[piece.jobId] = abs
      }
    }
  }
  return media
}
