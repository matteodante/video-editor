import { extractValidMediaFileEntriesFromDataTransfer } from '@/features/timeline/deps/media-library-resolver'
import { readDroppedSourceRange, type DroppableMediaType } from './dropped-media'

export type TimelineGhostPreviewType =
  | 'video'
  | 'audio'
  | 'text'
  | 'shape'
  | 'adjustment'
  | 'image'
  | 'lottie'
  | 'gltf'
  | 'composition'
  | 'external-file'

export interface DragMediaItem {
  mediaId: string
  mediaType: DroppableMediaType
  fileName: string
  duration: number
  sourceStart?: number
  sourceEnd?: number
  subclipId?: string
}

export interface ExternalDragPreviewEntry {
  label: string
  mediaType: DroppableMediaType
  duration?: number
  sourceFps?: number
  sourceRange?: { sourceStart: number; sourceEnd: number }
  hasLinkedAudio?: boolean
}

export function getGhostPreviewItemClasses(type: TimelineGhostPreviewType): string {
  if (type === 'composition') {
    return 'border-zinc-400 bg-zinc-600/20'
  }
  if (type === 'external-file') {
    return 'border-primary bg-primary/15'
  }
  if (type === 'video') {
    return 'border-timeline-video bg-timeline-video/20'
  }
  if (type === 'audio') {
    return 'border-timeline-audio bg-timeline-audio/20'
  }
  if (type === 'text') {
    return 'border-timeline-text bg-timeline-text/20'
  }
  if (type === 'shape') {
    return 'border-timeline-shape bg-timeline-shape/20'
  }
  if (type === 'adjustment') {
    return 'border-slate-400 bg-slate-400/15'
  }
  return 'border-timeline-image bg-timeline-image/20'
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0
}

export function isDroppableMediaType(value: unknown): value is DroppableMediaType {
  return (
    value === 'video' ||
    value === 'audio' ||
    value === 'image' ||
    value === 'lottie' ||
    value === 'gltf'
  )
}

export function isValidDragMediaItem(value: unknown): value is DragMediaItem {
  if (!value || typeof value !== 'object') return false
  const candidate = value as Partial<DragMediaItem>
  return (
    isNonEmptyString(candidate.mediaId) &&
    isDroppableMediaType(candidate.mediaType) &&
    isNonEmptyString(candidate.fileName) &&
    typeof candidate.duration === 'number' &&
    Number.isFinite(candidate.duration) &&
    !readDroppedSourceRange(candidate, candidate.mediaType).invalid
  )
}

export function buildExternalPreviewSignature(dataTransfer: Pick<DataTransfer, 'items'>): string {
  return `${dataTransfer.items.length}:${Array.from(dataTransfer.items)
    .map((item) => `${item.kind}:${item.type || 'unknown'}`)
    .join('|')}`
}

export async function resolveExternalDragPreviewEntries(
  dataTransfer: DataTransfer,
): Promise<ExternalDragPreviewEntry[] | null> {
  const { supported, entries } = await extractValidMediaFileEntriesFromDataTransfer(dataTransfer)
  if (!supported) {
    return null
  }

  return entries.flatMap((entry) =>
    entry.mediaType === 'video' ||
    entry.mediaType === 'audio' ||
    entry.mediaType === 'image' ||
    entry.mediaType === 'lottie' ||
    entry.mediaType === 'gltf'
      ? [
          {
            label: entry.file.name,
            mediaType: entry.mediaType,
          },
        ]
      : [],
  )
}
