import type { MediaMetadata } from '@/types/storage'
import { saveThumbnail, updateMedia } from '@/infrastructure/storage'
import { extractNativeImageThumbnailBlob } from '../services/media-processor-service'
import { importMediaLibraryService } from '../services/media-library-service-loader'
import { useMediaLibraryStore } from '../stores/media-library-store'

function fitThumbnailDimensions(width: number, height: number, maxSize: number) {
  const safeW = Math.max(1, width || 320)
  const safeH = Math.max(1, height || 180)
  const scale = Math.min(maxSize / safeW, maxSize / safeH, 1)
  return {
    width: Math.max(1, Math.round(safeW * scale)),
    height: Math.max(1, Math.round(safeH * scale)),
  }
}

const inFlight = new Map<string, Promise<string | null>>()
const attemptedMissing = new Set<string>()

async function createImageThumbnailBlob(media: MediaMetadata): Promise<Blob | null> {
  if (media.filePath) {
    const nativeBlob = await extractNativeImageThumbnailBlob(
      media.id,
      media.filePath,
      media.width,
      media.height,
      320,
    )
    if (nativeBlob) return nativeBlob
  }
  const { mediaLibraryService } = await importMediaLibraryService()
  const sourceBlob = await mediaLibraryService.getMediaFile(media)
  if (!sourceBlob) return null
  const { generateThumbnail } = await import('./thumbnail-generator')
  const file = new File([sourceBlob], media.fileName, { type: media.mimeType })
  return generateThumbnail(file, { maxSize: 320, quality: 0.6 })
}

/**
 * Generates and persists a thumbnail lazily for image media (e.g. agent-linked stills)
 * that arrived in the library without a stored thumbnail.
 */
export function ensureLazyImageThumbnail(media: MediaMetadata): Promise<string | null> {
  if (!media.mimeType.startsWith('image/')) return Promise.resolve(null)
  const existing = inFlight.get(media.id)
  if (existing) return existing
  const attemptKey = `${media.id}:${media.filePath ?? ''}`
  if (attemptedMissing.has(attemptKey)) return Promise.resolve(null)

  const projectIdAtStart = useMediaLibraryStore.getState().currentProjectId
  const isMediaStillCurrent = (): boolean => {
    const state = useMediaLibraryStore.getState()
    return state.currentProjectId === projectIdAtStart && Boolean(state.mediaById[media.id])
  }

  const job = (async (): Promise<string | null> => {
    try {
      const blob = await createImageThumbnailBlob(media)
      if (!blob) {
        attemptedMissing.add(attemptKey)
        return null
      }
      if (!isMediaStillCurrent()) return null
      const dims = fitThumbnailDimensions(media.width, media.height, 320)
      const thumbnailId = crypto.randomUUID()
      await saveThumbnail({
        id: thumbnailId,
        mediaId: media.id,
        blob,
        timestamp: 0,
        width: dims.width,
        height: dims.height,
      })
      if (!isMediaStillCurrent()) return null
      await updateMedia(media.id, { thumbnailId })
      const { mediaLibraryService } = await importMediaLibraryService()
      mediaLibraryService.clearThumbnailCache(media.id)
      const url = await mediaLibraryService.getThumbnailBlobUrl(media.id, thumbnailId)
      if (!isMediaStillCurrent()) return null
      useMediaLibraryStore.setState((state) => {
        if (state.currentProjectId !== projectIdAtStart) return state
        const current = state.mediaById[media.id]
        if (!current) return state
        const updated = { ...current, thumbnailId }
        return {
          mediaItems: state.mediaItems.map((m) => (m.id === media.id ? updated : m)),
          mediaById: { ...state.mediaById, [media.id]: updated },
        }
      })
      return url
    } catch {
      attemptedMissing.add(attemptKey)
      return null
    } finally {
      inFlight.delete(media.id)
    }
  })()

  inFlight.set(media.id, job)
  return job
}

export function resetLazyImageThumbnailState(): void {
  inFlight.clear()
  attemptedMissing.clear()
}
