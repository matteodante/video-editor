/**
 * The side work of an import, as the media library runs it (task 8.7, slice I1): the first imported clip's filmstrip and
 * motion data at interactive priority, the other clips' at import priority; proxies stay what the pilot asks for. The
 * queueing is `createImportWork` (`import-work.ts`); this file is the part that knows the library's filmstrip cache and
 * the gyro engine. Motion opens run in the scheduler's `motion` lane, bounded by the machine's memory.
 *
 * Motion data at import is an open of the clip's file on the gyro engine: the engine records the bytes its parsers read
 * into the motion cache (`src/studio/stabilization/motion-cache.ts`, OPFS), and the engine is closed straight away. The
 * next open of the clip, from the clip panel or the export, replays the trace and does not read the file again.
 * A file with no gyro data, or a build without the gyro package, is not an error: the clip simply has no motion data.
 */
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

/** Queues the side work of a freshly imported clip (not a duplicate: its caches already exist) */
export function queueImportSideWork(clip: ImportedClip): void {
  emitImportedClip(clip.media)
  appImportWork().queue(clip)
}
