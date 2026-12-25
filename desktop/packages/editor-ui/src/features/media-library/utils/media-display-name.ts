import type { MediaMetadata } from '@/types/storage'

export function getMediaDisplayName(
  media: Pick<MediaMetadata, 'fileName' | 'displayName'>,
): string {
  const custom = media.displayName?.trim()
  return custom ? custom : media.fileName
}
