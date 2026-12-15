import { createLogger } from '@/shared/logging/logger'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { dataUrlToBlob } from '@/shared/utils/data-url'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { useMediaLibraryStore } from '../stores/media-library-store'
import {
  buildSubCompositionPreviewSignature,
  buildSubCompositionThumbnailProjectJson,
  getSubCompositionThumbnailFrame,
  useCompositionsStore,
  type SubComposition,
} from '../deps/timeline-contract'
import { getThumbnailDimensions } from './media-asset-helpers'

const logger = createLogger('CompoundClipThumbnailService')
const THUMBNAIL_MAX_SIZE = 320

class CompoundClipThumbnailService {
  private thumbnailUrlCache = new Map<string, { signature: string; url: string }>()
  private pending = new Map<string, { signature: string; promise: Promise<string | null> }>()

  async getThumbnailBlobUrl(compositionId: string): Promise<string | null> {
    const { compositionById, compositions } = useCompositionsStore.getState()
    const composition = compositionById[compositionId]
    if (!composition) {
      return null
    }

    const renderProjectFrame =
      typeof window !== 'undefined' ? window.editorHost?.media?.renderProjectFrame : undefined
    if (!renderProjectFrame) {
      return this.thumbnailUrlCache.get(compositionId)?.url ?? null
    }

    const signature = buildSubCompositionPreviewSignature(compositionId, compositionById)
    const cached = this.thumbnailUrlCache.get(compositionId)
    if (cached?.signature === signature) {
      return cached.url
    }

    const pending = this.pending.get(compositionId)
    if (pending?.signature === signature) {
      return pending.promise
    }

    const promise = this.generateThumbnailBlobUrl(
      composition,
      compositions,
      signature,
      renderProjectFrame,
    ).finally(() => {
      const currentPending = this.pending.get(compositionId)
      if (currentPending?.promise === promise) {
        this.pending.delete(compositionId)
      }
    })

    this.pending.set(compositionId, { signature, promise })
    return promise
  }

  private async generateThumbnailBlobUrl(
    composition: SubComposition,
    compositions: readonly SubComposition[],
    signature: string,
    renderProjectFrame: NonNullable<
      NonNullable<NonNullable<typeof window.editorHost>['media']>['renderProjectFrame']
    >,
  ): Promise<string | null> {
    const compositionId = composition.id

    try {
      const thumbnailDimensions = getThumbnailDimensions(
        composition.width,
        composition.height,
        THUMBNAIL_MAX_SIZE,
      )
      const allItems = compositions.flatMap((c) => c.items)
      const mediaFiles = buildProjectMediaMap(
        useMediaLibraryStore.getState().mediaItems,
        getWorkspaceRoot(),
        undefined,
        allItems,
      )
      const projectJson = buildSubCompositionThumbnailProjectJson({
        composition,
        compositions,
        mediaFiles,
        width: thumbnailDimensions.width,
        height: thumbnailDimensions.height,
      })
      const targetFrame = getSubCompositionThumbnailFrame(composition.durationInFrames)
      const dataUrl = await renderProjectFrame(projectJson, targetFrame, mediaFiles)
      const thumbnailBlob = dataUrlToBlob(dataUrl)

      const nextUrl = URL.createObjectURL(thumbnailBlob)
      const currentPending = this.pending.get(compositionId)
      if (currentPending?.signature !== signature) {
        URL.revokeObjectURL(nextUrl)
        return this.thumbnailUrlCache.get(compositionId)?.url ?? null
      }

      const previous = this.thumbnailUrlCache.get(compositionId)
      if (previous && previous.url !== nextUrl) {
        URL.revokeObjectURL(previous.url)
      }

      this.thumbnailUrlCache.set(compositionId, { signature, url: nextUrl })
      return nextUrl
    } catch (error) {
      logger.warn(`Failed to generate thumbnail for compound clip ${compositionId}:`, error)
      return this.thumbnailUrlCache.get(compositionId)?.url ?? null
    }
  }

  clearThumbnailCache(compositionId: string): void {
    const cached = this.thumbnailUrlCache.get(compositionId)
    if (!cached) {
      return
    }

    URL.revokeObjectURL(cached.url)
    this.thumbnailUrlCache.delete(compositionId)
  }
}

export const compoundClipThumbnailService = new CompoundClipThumbnailService()
