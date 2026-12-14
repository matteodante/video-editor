import { blobUrlManager } from '@/infrastructure/browser/blob-url-manager'
import { getMedia, updateMedia } from '@/infrastructure/storage'
import { createLogger } from '@/shared/logging/logger'
import type { MediaMetadata } from '@/types/storage'
import {
  readWorkspaceBlob,
  removeWorkspaceCacheEntry,
} from '@/infrastructure/storage/workspace-fs/cache-mirror'
import { previewAudioPath } from '@/infrastructure/storage/workspace-fs/paths'
import { requireWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { exists, writeBlob } from '@/infrastructure/storage/workspace-fs/fs-primitives'
import { audioBufferToWavBlob, int16StereoToWavBlob } from './audio-buffer-wav'

const log = createLogger('PreviewAudioConform')

const PREVIEW_AUDIO_CONFORM_MIME_TYPE = 'audio/wav'

const pendingPreviewAudioConformLoads = new Map<string, Promise<string | null>>()
const pendingPreviewAudioConformPersists = new Map<string, Promise<void>>()

function getPreviewAudioConformCacheKey(mediaId: string): string {
  return `preview-audio:${mediaId}`
}

export async function isPreviewAudioConformed(mediaId: string): Promise<boolean> {
  const media = await getMedia(mediaId)
  if (!media?.previewAudioConformedAt) {
    return false
  }
  try {
    return await exists(requireWorkspaceRoot(), previewAudioPath(mediaId))
  } catch {
    return false
  }
}

export async function resolvePreviewAudioConformUrl(mediaId: string): Promise<string | null> {
  const cacheKey = getPreviewAudioConformCacheKey(mediaId)
  const cached = blobUrlManager.get(cacheKey)
  if (cached) {
    return cached
  }

  const pending = pendingPreviewAudioConformLoads.get(mediaId)
  if (pending) {
    return pending
  }

  const promise = (async () => {
    try {
      const media = await getMedia(mediaId)
      if (!media?.previewAudioConformedAt) {
        return null
      }
      const mimeType = media.previewAudioMimeType || PREVIEW_AUDIO_CONFORM_MIME_TYPE

      const workspaceBlob = await readWorkspaceBlob(previewAudioPath(mediaId))
      if (!workspaceBlob) {
        return null
      }
      return blobUrlManager.acquire(
        cacheKey,
        new Blob([await workspaceBlob.arrayBuffer()], { type: mimeType }),
      )
    } catch (err) {
      log.warn('Failed to resolve preview audio conform asset', { mediaId, err })
      return null
    } finally {
      pendingPreviewAudioConformLoads.delete(mediaId)
    }
  })()

  pendingPreviewAudioConformLoads.set(mediaId, promise)
  return promise
}

function persistConform(mediaId: string, buildBlob: () => Blob): Promise<void> {
  const pending = pendingPreviewAudioConformPersists.get(mediaId)
  if (pending) {
    return pending
  }

  const promise = (async () => {
    const media = await getMedia(mediaId)
    if (!media) {
      return
    }

    if (media.previewAudioConformedAt) {
      try {
        if (await exists(requireWorkspaceRoot(), previewAudioPath(mediaId))) {
          return
        }
      } catch {
        // Existence check failed — fall through and re-persist defensively.
      }
    }

    const cacheKey = getPreviewAudioConformCacheKey(mediaId)
    const wavBlob = buildBlob()
    if (!blobUrlManager.get(cacheKey)) {
      blobUrlManager.acquire(cacheKey, wavBlob)
    }

    const bytes = await wavBlob.arrayBuffer()
    await writeBlob(requireWorkspaceRoot(), previewAudioPath(mediaId), new Uint8Array(bytes))

    await updateMedia(mediaId, {
      previewAudioMimeType: PREVIEW_AUDIO_CONFORM_MIME_TYPE,
      previewAudioConformedAt: Date.now(),
    })
  })()
    .catch((err) => {
      log.warn('Failed to persist preview audio conform asset', { mediaId, err })
    })
    .finally(() => {
      pendingPreviewAudioConformPersists.delete(mediaId)
    })

  pendingPreviewAudioConformPersists.set(mediaId, promise)
  return promise
}

export function persistPreviewAudioConform(mediaId: string, buffer: AudioBuffer): Promise<void> {
  return persistConform(mediaId, () => audioBufferToWavBlob(buffer))
}

export function persistPreviewAudioConformFromInt16(
  mediaId: string,
  left: Int16Array,
  right: Int16Array,
  sampleRate: number,
): Promise<void> {
  return persistConform(mediaId, () => int16StereoToWavBlob(left, right, sampleRate))
}

export async function deletePreviewAudioConform(
  mediaOrId: MediaMetadata | string,
  options?: { clearMetadata?: boolean },
): Promise<void> {
  const mediaId = typeof mediaOrId === 'string' ? mediaOrId : mediaOrId.id
  const media = typeof mediaOrId === 'string' ? await getMedia(mediaOrId) : mediaOrId

  pendingPreviewAudioConformLoads.delete(mediaId)
  pendingPreviewAudioConformPersists.delete(mediaId)
  blobUrlManager.invalidate(getPreviewAudioConformCacheKey(mediaId))

  await removeWorkspaceCacheEntry(previewAudioPath(mediaId))

  if (options?.clearMetadata && media) {
    try {
      await updateMedia(mediaId, {
        previewAudioMimeType: undefined,
        previewAudioConformedAt: undefined,
      })
    } catch (err) {
      log.warn('Failed to clear preview audio conform metadata', { mediaId, err })
    }
  }
}
