import { useEditorStore, useMediaLibraryStore, useSourcePlayerStore } from '../deps/media-library'

const SCENE_SELECTION_DURATION_SEC = 3

export function seekToScene(mediaId: string, timeSec: number): void {
  const media = useMediaLibraryStore.getState().mediaById[mediaId]
  if (!media) return
  const fps = media.fps || 30
  const sourceDurationFrames = Math.max(1, Math.round(media.duration * fps))
  const frame = Math.max(0, Math.min(sourceDurationFrames - 1, Math.round(timeSec * fps)))
  const outFrame = Math.min(
    sourceDurationFrames,
    frame + Math.max(1, Math.round(SCENE_SELECTION_DURATION_SEC * fps)),
  )

  const source = useSourcePlayerStore.getState()
  source.playerMethods?.pause()
  source.setCurrentMediaId(mediaId)
  source.clearInOutPoints()
  source.setInPoint(frame)
  source.setOutPoint(outFrame)
  source.setPendingSeekFrame(frame)
  useEditorStore.getState().setSourcePreviewMediaId(mediaId)
}
