import type { AiBridge } from '@editor/host-bridge'
import { resolveEngineSource, type EngineJob } from '@/features/media-library/services/engine-source'
import { mediaLibraryService } from '@/features/media-library/services/media-library-service'
import type { MediaMetadata } from '@/types/storage'

/** Asks the engine about a media file, at the path it can open it at. */
export async function askEngine<T>(
  media: MediaMetadata,
  job: EngineJob,
  ask: (ai: AiBridge, absPath: string) => Promise<T>,
): Promise<T> {
  const ai = window.editorHost?.ai
  if (!ai) throw new Error('this needs the desktop engine')
  const source = await resolveEngineSource(media, job, () => mediaLibraryService.getMediaFile(media))
  try {
    return await ask(ai, source.absPath)
  } finally {
    await source.release()
  }
}
