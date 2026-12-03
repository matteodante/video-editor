import type { MediaMetadata } from '@/types/storage'
import { useSettingsStore } from '@/features/settings/stores/settings-store'
import { emitImportedClip } from './imported-clips'
import { getSideWork } from './index'
import { createImportWork, type ImportWork, type ImportWorkRunners } from './import-work'

export interface ImportedClip {
  media: MediaMetadata
  file?: File
  url?: string
}

export function canStabilizeAtImport(_media: MediaMetadata): boolean {
  return false
}

const runners: ImportWorkRunners<ImportedClip> = {
  async filmstrip({ media, file, url: sourceUrl }) {
    const [{ filmstripCache }, { blobUrlManager }, { registerKeyframeIndex }] = await Promise.all([
      import('@/features/timeline/services/filmstrip-cache'),
      import('@/_legacy/infrastructure/browser/blob-url-manager'),
      import('@/shared/utils/keyframe-index-registry'),
    ])
    const url = file
      ? blobUrlManager.acquire(media.id, file, {
          mediaId: media.id,
          storageType: media.storageType,
          fileHandle: media.storageType === 'handle' ? media.fileHandle : undefined,
          opfsPath: media.storageType === 'opfs' ? media.opfsPath : undefined,
          fileSize: media.fileSize,
        })
      : sourceUrl
        ? blobUrlManager.registerUrl(media.id, sourceUrl)
        : null
    if (!url) return
    try {
      if (media.keyframeTimestamps && media.keyframeTimestamps.length > 0) {
        registerKeyframeIndex(url, media.keyframeTimestamps)
      }
      await filmstripCache.getFilmstrip(media.id, url, media.duration)
    } finally {
      blobUrlManager.release(media.id)
    }
  },

  async motionData(_clip) {
    // Native Rust gyro motion parsing arrives in M7 (`drone-gyroflow`).
  },
}

let importWork: ImportWork<ImportedClip> | null = null

function appImportWork(): ImportWork<ImportedClip> {
  importWork ??= createImportWork<ImportedClip>({
    scheduler: getSideWork(),
    runners,
    isVideo: ({ media }) => media.mimeType.startsWith('video/'),
    canStabilize: ({ media }) => canStabilizeAtImport(media),
    wantsFilmstrips: () => {
      const { showFilmstrips, enableFilmstripExtraction } = useSettingsStore.getState()
      return showFilmstrips && enableFilmstripExtraction
    },
    nameOf: ({ media }) => media.fileName,
  })
  return importWork
}

export function queueImportSideWork(clip: ImportedClip): void {
  emitImportedClip(clip.media)
  appImportWork().queue(clip)
}
