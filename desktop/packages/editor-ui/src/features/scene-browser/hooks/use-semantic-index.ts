import { useEffect, useRef, useState } from 'react'
import { createLogger } from '@/shared/logging/logger'
import { useMediaLibraryStore } from '../deps/media-library'
import { useSettingsStore } from '../deps/settings'
import {
  ensureEmbeddingsLoaded,
  indexMediaCaptions,
  indexMediaImageCaptions,
  isMediaMissingEmbeddings,
  isMediaMissingImageEmbeddings,
} from '../utils/embeddings-cache'

const log = createLogger('SceneBrowser:SemanticIndex')

export interface SemanticIndexProgress {
  indexing: number
  indexTotal: number
  loadingModel: boolean
  lastCompletedAt: number
}

const INITIAL_PROGRESS: SemanticIndexProgress = {
  indexing: 0,
  indexTotal: 0,
  loadingModel: false,
  lastCompletedAt: 0,
}

export function useSemanticIndex(): SemanticIndexProgress {
  const mode = useSettingsStore((s) => s.captionSearchMode)
  const mediaItems = useMediaLibraryStore((s) => s.mediaItems)
  const taggingMediaIds = useMediaLibraryStore((s) => s.taggingMediaIds)
  const [progress, setProgress] = useState<SemanticIndexProgress>(INITIAL_PROGRESS)
  const runIdRef = useRef(0)

  useEffect(() => {
    if (mode !== 'semantic') {
      setProgress(INITIAL_PROGRESS)
      return
    }

    const runId = ++runIdRef.current

    const candidates = mediaItems.filter(
      (media) => (media.aiCaptions?.length ?? 0) > 0 && !taggingMediaIds.has(media.id),
    )
    if (candidates.length === 0) {
      setProgress(INITIAL_PROGRESS)
      return
    }

    let cancelled = false

    void (async () => {
      await Promise.all(candidates.map((media) => ensureEmbeddingsLoaded(media.id)))
      if (cancelled || runId !== runIdRef.current) return

      const needsTextIndex = candidates.filter((media) => isMediaMissingEmbeddings(media.id))
      const needsImageIndex = candidates.filter((media) => isMediaMissingImageEmbeddings(media.id))
      const totalToIndex = needsTextIndex.length + needsImageIndex.length
      if (totalToIndex === 0) {
        setProgress(INITIAL_PROGRESS)
        return
      }

      setProgress({
        indexing: 0,
        indexTotal: totalToIndex,
        loadingModel: true,
        lastCompletedAt: 0,
      })

      let done = 0
      const advance = () => {
        done += 1
        setProgress({
          indexing: done,
          indexTotal: totalToIndex,
          loadingModel: false,
          lastCompletedAt: Date.now(),
        })
      }

      for (const media of needsTextIndex) {
        if (cancelled || runId !== runIdRef.current) return
        try {
          await indexMediaCaptions(media.id)
        } catch (error) {
          log.warn('Retroactive text embedding failed', {
            mediaId: media.id,
            fileName: media.fileName,
            error,
          })
        }
        advance()
      }

      for (const media of needsImageIndex) {
        if (cancelled || runId !== runIdRef.current) return
        try {
          await indexMediaImageCaptions(media.id)
        } catch (error) {
          log.warn('Retroactive image embedding failed', {
            mediaId: media.id,
            fileName: media.fileName,
            error,
          })
        }
        advance()
      }

      if (!cancelled && runId === runIdRef.current) {
        setProgress(INITIAL_PROGRESS)
      }
    })()

    return () => {
      cancelled = true
    }
  }, [mode, mediaItems, taggingMediaIds])

  return progress
}
