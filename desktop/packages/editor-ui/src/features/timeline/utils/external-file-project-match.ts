import { useProjectMediaMatchDialogStore } from '@/shared/state/project-media-match-dialog'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import {
  getMimeType,
  mediaProcessorService,
  type ExtractedMediaFileEntry,
} from '@/features/timeline/deps/media-library-resolver'

export async function preflightFirstTimelineVideoProjectMatch(
  entries: ExtractedMediaFileEntry[],
): Promise<void> {
  const currentProjectId = useMediaLibraryStore.getState().currentProjectId
  if (!currentProjectId) {
    return
  }

  const hasExistingProjectVideo = useMediaLibraryStore
    .getState()
    .mediaItems.some((item) => item.mimeType.startsWith('video/'))
  if (hasExistingProjectVideo) {
    return
  }

  for (const entry of entries) {
    if (entry.mediaType !== 'video') continue
    const probe = await mediaProcessorService.processMedia(entry.file, getMimeType(entry.file), {
      generateThumbnail: false,
      fastMetadata: true,
      sourcePath: entry.sourcePath,
    }).catch(() => null)
    if (probe?.metadata.type !== 'video') continue
    await useProjectMediaMatchDialogStore.getState().requestProjectMediaMatch(currentProjectId, {
      fileName: entry.file.name,
      width: probe.metadata.width,
      height: probe.metadata.height,
      fps: probe.metadata.fps,
    })
    return
  }
}
