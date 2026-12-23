import { createLogger } from '@/shared/logging/logger'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { dataUrlToBlob } from '@/shared/utils/data-url'
import { usePlaybackStore } from '@/shared/state/playback'
import { useProjectStore } from '../deps/projects'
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
/** Each render holds the engine, so one runs at a time with room for the person's own commands between them. */
const RENDER_PAUSE_MS = 250
/** A card that already shows a picture is drawn again only once the edits and the playback stop. */
const QUIET_MS = 1500

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

class CompoundClipThumbnailService {
  private thumbnailUrlCache = new Map<string, { signature: string; url: string }>()
  private pending = new Map<string, { signature: string; promise: Promise<string | null> }>()
  private queue: Promise<unknown> = Promise.resolve()
  private lastChangeAt = -Infinity
  private projectId: string | undefined

  async getThumbnailBlobUrl(compositionId: string): Promise<string | null> {
    this.startOverInAnotherProject()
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

    const showsPicture = cached !== undefined
    if (showsPicture) this.lastChangeAt = performance.now()
    const projectId = this.projectId
    // The same promise, not only the same signature: a copy of a project has equal compositions.
    const isSuperseded = () =>
      this.pending.get(compositionId)?.promise !== promise ||
      useProjectStore.getState().currentProject?.id !== projectId
    const currentUrl = () => this.thumbnailUrlCache.get(compositionId)?.url ?? null
    const draw = async () => {
      // Waits outside the queue, so a card without a picture never waits behind one that has it.
      while (
        showsPicture &&
        !isSuperseded() &&
        (performance.now() - this.lastChangeAt < QUIET_MS || usePlaybackStore.getState().isPlaying)
      ) {
        await wait(RENDER_PAUSE_MS)
      }
      return this.inTurn(async () =>
        isSuperseded()
          ? null
          : this.generateThumbnailBlobUrl(composition, compositions, signature, renderProjectFrame, isSuperseded),
      )
    }
    const promise: Promise<string | null> = Promise.resolve()
      .then(draw)
      .then((url) => url ?? currentUrl())
      .finally(() => {
      const currentPending = this.pending.get(compositionId)
      if (currentPending?.promise === promise) {
        this.pending.delete(compositionId)
      }
    })

    this.pending.set(compositionId, { signature, promise })
    return promise
  }

  /** Runs one render after the other; a turn that drew nothing lets the next one start at once. */
  private inTurn(render: () => Promise<string | null>): Promise<string | null> {
    const turn = this.queue.then(render)
    this.queue = turn.then(
      (url) => (url === null ? undefined : wait(RENDER_PAUSE_MS)),
      () => undefined,
    )
    return turn
  }

  /** Projects share composition ids, so the pictures of one are never shown or drawn in another. */
  private startOverInAnotherProject(): void {
    const projectId = useProjectStore.getState().currentProject?.id
    if (projectId === this.projectId) return
    this.projectId = projectId
    for (const { url } of this.thumbnailUrlCache.values()) URL.revokeObjectURL(url)
    this.thumbnailUrlCache.clear()
    this.pending.clear()
    this.lastChangeAt = -Infinity
  }

  private async generateThumbnailBlobUrl(
    composition: SubComposition,
    compositions: readonly SubComposition[],
    signature: string,
    renderProjectFrame: NonNullable<
      NonNullable<NonNullable<typeof window.editorHost>['media']>['renderProjectFrame']
    >,
    isSuperseded: () => boolean,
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
      if (isSuperseded()) return this.thumbnailUrlCache.get(compositionId)?.url ?? null
      const nextUrl = URL.createObjectURL(dataUrlToBlob(dataUrl))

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
