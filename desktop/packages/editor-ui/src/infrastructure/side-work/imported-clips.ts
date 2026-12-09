import type { MediaMetadata } from '@/types/storage'

type ImportedClipListener = (media: MediaMetadata) => void

const listeners = new Set<ImportedClipListener>()

export function onImportedClip(listener: ImportedClipListener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function emitImportedClip(media: MediaMetadata): void {
  for (const listener of listeners) listener(media)
}
