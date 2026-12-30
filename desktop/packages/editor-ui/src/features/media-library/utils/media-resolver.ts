import { mediaSourceByFileName } from '@/infrastructure/storage/workspace-fs/paths'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { proxyService } from '@/features/media-library/services/proxy-service'
import { getSharedProxyKey } from '@/features/media-library/utils/proxy-key'
import { pendingMediaRequests as pendingRequests } from '@/features/media-library/utils/media-resolver-requests'
import { blobUrlManager } from '@/infrastructure/browser/blob-url-manager'
import { registerKeyframeIndex } from '@/shared/utils/keyframe-index-registry'
import type { TimelineTrack } from '@/types/timeline'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('MediaResolver')

function markBlobMissing(mediaId: string, fileName: string | undefined): string {
  logger.warn(`Media blob not found: ${mediaId}`)
  useMediaLibraryStore.getState().markMediaBroken(mediaId, {
    mediaId,
    fileName: fileName ?? 'Unknown file',
    errorType: 'file_missing',
  })
  return ''
}

export async function resolveMediaUrl(mediaId: string): Promise<string> {
  const cached = blobUrlManager.get(mediaId)
  if (cached) {
    return cached
  }

  if (pendingRequests.has(mediaId)) {
    return pendingRequests.get(mediaId)!
  }

  const requestPromise = (async () => {
    const { mediaLibraryService, FileAccessError } =
      await import('@/features/media-library/services/media-library-service')

    try {
      const media = await mediaLibraryService.getMedia(mediaId)

      if (!media) {
        logger.warn(`Media not found: ${mediaId}`)
        return ''
      }

      const host = getHostBridge()
      const filePath = media.storageType === 'workspace' && host?.workspace
        ? await host.workspace.resolvePath(mediaSourceByFileName(media.id, media.fileName).join('/'))
        : media.storageType === 'path' ? media.filePath : undefined
      if (filePath && host?.files) {
        const { pathMediaUrl } = await import('@/studio/media/path-media')
        const url = await pathMediaUrl({ id: media.id, filePath })
        return url ?? markBlobMissing(mediaId, media.fileName)
      }
      const blob = await mediaLibraryService.getMediaFile(media)

      if (!blob) return markBlobMissing(mediaId, media.fileName)

      const blobUrl = blobUrlManager.acquire(mediaId, blob, {
        mediaId,
        storageType: media.storageType,
        fileHandle: media.storageType === 'handle' ? media.fileHandle : undefined,
        fileSize: media.fileSize,
      })

      if (media.keyframeTimestamps && media.keyframeTimestamps.length > 0) {
        registerKeyframeIndex(blobUrl, media.keyframeTimestamps)
      }

      useMediaLibraryStore.getState().markMediaHealthy(mediaId)

      return blobUrl
    } catch (error) {
      logger.error(`Failed to resolve media ${mediaId}:`, error)

      if (error instanceof FileAccessError) {
        const media = await mediaLibraryService.getMedia(mediaId)
        useMediaLibraryStore.getState().markMediaBroken(mediaId, {
          mediaId,
          fileName: media?.fileName ?? 'Unknown file',
          errorType: error.type === 'permission_denied' ? 'permission_denied' : 'file_missing',
        })
      }

      return ''
    } finally {
      pendingRequests.delete(mediaId)
    }
  })()

  pendingRequests.set(mediaId, requestPromise)

  return requestPromise
}

export function resolveProxyUrl(mediaId: string): string | null {
  const media = useMediaLibraryStore.getState().mediaById[mediaId]
  if (media) {
    const proxyKey = getSharedProxyKey(media)
    if (proxyService.getProxyKey(mediaId) !== proxyKey) {
      proxyService.setProxyKey(mediaId, proxyKey)
    }
    return proxyService.getProxyBlobUrl(mediaId, proxyKey)
  }

  return proxyService.getProxyBlobUrl(mediaId)
}

export async function resolveMediaUrls(
  tracks: TimelineTrack[],
  options?: { useProxy?: boolean; signal?: AbortSignal },
): Promise<TimelineTrack[]> {
  const useProxy = options?.useProxy ?? true
  const signal = options?.signal

  const resolvedTracks: TimelineTrack[] = structuredClone(tracks)

  const resolutionPromises: Promise<void>[] = []

  for (const track of resolvedTracks) {
    for (const item of track.items) {
      if (
        item.mediaId &&
        (item.type === 'video' ||
          item.type === 'audio' ||
          item.type === 'image' ||
          item.type === 'lottie' ||
          item.type === 'gltf')
      ) {
        const promise = resolveMediaUrl(item.mediaId).then((blobUrl) => {
          if (useProxy && item.type === 'video') {
            const proxyUrl = resolveProxyUrl(item.mediaId!)
            item.src = proxyUrl || blobUrl
            item.audioSrc = blobUrl
          } else {
            item.src = blobUrl
            if (item.type === 'video') {
              item.audioSrc = blobUrl
            }
          }
        })
        resolutionPromises.push(promise)
      }
    }
  }

  await Promise.all(resolutionPromises)

  if (signal?.aborted) {
    throw new DOMException('Media resolution aborted', 'AbortError')
  }

  return resolvedTracks
}
