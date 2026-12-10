import type { MediaMetadata } from '@/types/storage'
import { mediaSourceByFileName } from '@/infrastructure/storage/workspace-fs/paths'

interface ShadowPieceLike {
  jobId?: unknown
  path?: unknown
}

interface ItemWithShadowLike {
  shadowRemoval?: {
    pieces?: unknown
  } | null
}

export function safePieceRelativePath(raw: unknown): string | null {
  if (typeof raw !== 'string') return null
  if (
    !raw ||
    raw.includes('\0') ||
    raw.startsWith('/') ||
    raw.startsWith('\\') ||
    /^[a-zA-Z]:/.test(raw)
  ) {
    return null
  }
  const normalized = raw.replace(/\\+/g, '/')
  const segments = normalized.split('/')
  if (segments.some((seg) => seg === '' || seg === '.' || seg === '..')) {
    return null
  }
  return normalized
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

function trimWorkspaceRoot(workspaceRoot: string | null): string | null {
  return workspaceRoot ? workspaceRoot.replace(/[/\\]+$/, '') : null
}

/** Absolute path of a media file on disk, or `null` when it has none (not linked, no workspace). */
export function resolveMediaFilePath(
  item: Pick<MediaMetadata, 'id' | 'storageType' | 'filePath' | 'fileName'>,
  workspaceRoot: string | null,
): string | null {
  if (item.storageType === 'path' && item.filePath) return item.filePath
  const cleanRoot = trimWorkspaceRoot(workspaceRoot)
  if (item.storageType === 'workspace' && cleanRoot) {
    return `${cleanRoot}/${mediaSourceByFileName(item.id, item.fileName).join('/')}`
  }
  return null
}

export function buildProjectMediaMap(
  mediaItems: readonly MediaMetadata[],
  workspaceRoot: string | null,
  existingMedia?: Record<string, string>,
  timelineItems?: readonly unknown[],
): Record<string, string> {
  const media: Record<string, string> = existingMedia ? { ...existingMedia } : {}
  const cleanRoot = trimWorkspaceRoot(workspaceRoot)
  for (const item of mediaItems) {
    const path = resolveMediaFilePath(item, cleanRoot)
    if (path) media[item.id] = path
  }
  if (cleanRoot && timelineItems && timelineItems.length > 0) {
    for (const piece of collectShadowPiecePaths(timelineItems)) {
      const rawPath = safePieceRelativePath(piece.path)
      if (!rawPath) continue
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
