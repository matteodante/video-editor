import type {
  MediaLibraryState,
  MediaLibraryActions,
  BrokenMediaInfo,
  OrphanedClipInfo,
} from '../types'
import type { TimelineItem } from '@/types/timeline'
import type { MediaMetadata } from '@/types/storage'
import { loadMediaLibraryService } from './media-library-service-access'
import { getMediaRelinkingTimelineActions } from './media-relinking-timeline-actions'
import { proxyService } from '../services/proxy-service'
import { getSharedProxyKey } from '../utils/proxy-key'
import {
  importFilmstripCache,
  importGifFrameCache,
  importTranscriptIgnoreStore,
  importWaveformCache,
} from '../deps/timeline-services'
import { blobUrlManager } from '@/infrastructure/browser/blob-url-manager'
import { createLogger } from '@/shared/logging/logger'
import { getHostBridge } from '@/studio/desktop/bridge'

const logger = createLogger('MediaRelinkingActions')

type Set = (
  partial:
    | Partial<MediaLibraryState>
    | ((state: MediaLibraryState & MediaLibraryActions) => Partial<MediaLibraryState>),
) => void
type Get = () => MediaLibraryState & MediaLibraryActions

function replaceMediaItem(set: Set, mediaId: string, updated: MediaMetadata): void {
  set((state) => ({
    mediaItems: state.mediaItems.map((item) => (item.id === mediaId ? updated : item)),
  }))
}

function applySuccessfulRelink(set: Set, get: Get, mediaId: string, updated: MediaMetadata): void {
  const previousMedia = get().mediaItems.find((item) => item.id === mediaId)
  const sourceChanged =
    !previousMedia ||
    previousMedia.fileSize !== updated.fileSize ||
    previousMedia.fileLastModified !== updated.fileLastModified ||
    Math.abs((previousMedia.duration ?? 0) - (updated.duration ?? 0)) > 0.05

  blobUrlManager.invalidate(mediaId)
  proxyService.cancelProxy(mediaId)
  proxyService.setProxyKey(mediaId, getSharedProxyKey(updated))
  get().clearProxyStatus(mediaId)
  if (proxyService.canGenerateProxy(updated.mimeType)) {
    void proxyService.loadExistingProxies([mediaId]).catch(() => undefined)
  }
  void importFilmstripCache()
    .then(({ filmstripCache }) => filmstripCache.clearMedia(mediaId))
    .catch(() => undefined)
  void importWaveformCache()
    .then(({ waveformCache }) => waveformCache.clearMedia(mediaId))
    .catch(() => undefined)
  void importGifFrameCache()
    .then(({ gifFrameCache }) => gifFrameCache.clearMedia(mediaId))
    .catch(() => undefined)
  void import('@/features/timeline/services/reverse-conform-service')
    .then(({ reverseConformService }) => reverseConformService.clearMedia(mediaId))
    .catch(() => undefined)
  if (sourceChanged) {
    void importTranscriptIgnoreStore()
      .then(({ useTranscriptIgnoreStore }) => useTranscriptIgnoreStore.getState().clearMedia(mediaId))
      .catch(() => undefined)
  }
  void import('../services/media-transcription-service')
    .then(({ mediaTranscriptionService }) =>
      mediaTranscriptionService.invalidateStaleTranscript(mediaId, {
        fileSize: updated.fileSize,
        fileLastModified: updated.fileLastModified,
        duration: updated.duration,
      }),
    )
    .catch(() => undefined)
  replaceMediaItem(set, mediaId, updated)
  const timelineActions = getMediaRelinkingTimelineActions()
  if (timelineActions) {
    const timelineFps = timelineActions.getFps()
    const sourceFps = updated.fps > 0 ? updated.fps : timelineFps
    const sourceDuration =
      updated.duration > 0 ? Math.round(updated.duration * sourceFps) : undefined
    for (const item of timelineActions.getItemsState().items) {
      if (item.mediaId !== mediaId) continue
      const clipUpdates: Record<string, unknown> = {
        src: undefined,
        reverseConformSrc: undefined,
        reverseConformPath: undefined,
        reverseConformKey: undefined,
        reverseConformPreviewSrc: undefined,
        reverseConformPreviewPath: undefined,
        reverseConformPreviewKey: undefined,
        reverseConformPreviewUsesProxy: undefined,
        reverseConformPreviewIsSourceLevel: undefined,
        reverseConformPreviewSourceDuration: undefined,
        reverseConformPreviewFps: undefined,
        reverseConformStatus: undefined,
        reverseConformLocalStart: undefined,
      }
      if (updated.width > 0 && updated.height > 0) {
        clipUpdates.sourceWidth = updated.width
        clipUpdates.sourceHeight = updated.height
      }
      if (sourceDuration !== undefined) {
        clipUpdates.sourceFps = sourceFps
        clipUpdates.sourceDuration = sourceDuration
      }
      if (sourceChanged) {
        clipUpdates.transcriptCaptions = undefined
      }
      timelineActions.updateProjectItem(item.id, clipUpdates as Partial<TimelineItem>)
    }
  }
  get().markMediaHealthy(mediaId)
}

function buildOrphanedClipRelinkUpdates(
  newMedia: MediaMetadata,
  fps: number,
): Partial<TimelineItem> {
  const updates: Record<string, unknown> = {
    mediaId: newMedia.id,
    label: newMedia.fileName,
    src: undefined,
    thumbnailUrl: undefined,
    waveformData: undefined,
    transcriptCaptions: undefined,
  }

  if (newMedia.width > 0 && newMedia.height > 0) {
    updates.sourceWidth = newMedia.width
    updates.sourceHeight = newMedia.height
  }

  if (newMedia.duration > 0) {
    const sourceFps = newMedia.fps > 0 ? newMedia.fps : fps
    updates.sourceFps = sourceFps
    updates.sourceDuration = Math.round(newMedia.duration * sourceFps)
  }

  return updates as Partial<TimelineItem>
}

function getOrphanedRelinkTargetIds(itemId: string, replacementMediaId: string): string[] {
  const timelineActions = getMediaRelinkingTimelineActions()
  if (!timelineActions) {
    logger.error('[getOrphanedRelinkTargetIds] Timeline relinking actions are not registered')
    return [itemId]
  }

  const { items, itemById } = timelineActions.getItemsState()
  const anchor = itemById[itemId]
  if (!anchor) {
    return [itemId]
  }

  const synchronizedItems = timelineActions.getSynchronizedLinkedItems(items, itemId)
  const targetMediaId = anchor.mediaId

  if (!targetMediaId || targetMediaId === replacementMediaId) {
    const alreadyRelinkedIds = synchronizedItems
      .filter((item) => item.mediaId === replacementMediaId)
      .map((item) => item.id)
    return alreadyRelinkedIds.length > 0 ? alreadyRelinkedIds : [itemId]
  }

  const targetIds = synchronizedItems
    .filter((item) => item.mediaId === targetMediaId)
    .map((item) => item.id)

  return targetIds.length > 0 ? targetIds : [itemId]
}

function getOrphanedRemovalTargetIds(itemIds: string[]): string[] {
  const expandedIds = new Set<string>()

  for (const itemId of itemIds) {
    const timelineActions = getMediaRelinkingTimelineActions()
    const anchor = timelineActions?.getItemsState().itemById[itemId]
    const targetIds = getOrphanedRelinkTargetIds(itemId, anchor?.mediaId ?? '')
    targetIds.forEach((targetId) => expandedIds.add(targetId))
  }

  return expandedIds.size > 0 ? Array.from(expandedIds) : itemIds
}

export function createRelinkingActions(
  set: Set,
  get: Get,
): Pick<
  MediaLibraryActions,
  | 'markMediaBroken'
  | 'markMediaHealthy'
  | 'dismissMissingMediaWarnings'
  | 'relinkMedia'
  | 'relinkMediaBatch'
  | 'relinkMediaPath'
  | 'relinkMediaPathBatch'
  | 'relinkMissingMediaFromFolder'
  | 'openMissingMediaDialog'
  | 'closeMissingMediaDialog'
  | 'setOrphanedClips'
  | 'clearOrphanedClips'
  | 'openOrphanedClipsDialog'
  | 'closeOrphanedClipsDialog'
  | 'relinkOrphanedClip'
  | 'removeOrphanedClips'
> {
  return {
    markMediaBroken: (id: string, info: BrokenMediaInfo) => {
      set((state) => {
        if (state.brokenMediaIds.includes(id)) {
          return state
        }
        const newInfo = new Map(state.brokenMediaInfo)
        newInfo.set(id, info)
        return {
          brokenMediaIds: [...state.brokenMediaIds, id],
          brokenMediaInfo: newInfo,
        }
      })
    },

    markMediaHealthy: (id: string) => {
      set((state) => {
        const newInfo = new Map(state.brokenMediaInfo)
        newInfo.delete(id)
        return {
          brokenMediaIds: state.brokenMediaIds.filter((bid) => bid !== id),
          brokenMediaInfo: newInfo,
          dismissedMissingMediaIds: (state.dismissedMissingMediaIds ?? []).filter(
            (bid) => bid !== id,
          ),
          orphanedClips: (state.orphanedClips ?? []).filter((orphan) => orphan.mediaId !== id),
        }
      })
    },

    dismissMissingMediaWarnings: (ids: string[]) => {
      set((state) => ({
        dismissedMissingMediaIds: Array.from(
          new Set([...(state.dismissedMissingMediaIds ?? []), ...ids]),
        ),
        showMissingMediaDialog: false,
      }))
    },

    relinkMedia: async (mediaId: string, newHandle: FileSystemFileHandle) => {
      try {
        const { mediaLibraryService } = await loadMediaLibraryService()
        const updated = await mediaLibraryService.relinkMediaHandle(mediaId, newHandle)
        applySuccessfulRelink(set, get, mediaId, updated)
        get().showNotification({
          type: 'success',
          message: `"${updated.fileName}" relinked successfully`,
        })

        return true
      } catch (error) {
        logger.error(`[relinkMedia] error:`, error)
        get().showNotification({
          type: 'error',
          message: error instanceof Error ? error.message : 'Failed to relink file',
        })
        return false
      }
    },

    relinkMediaBatch: async (relinks) => {
      const success: string[] = []
      const failed: string[] = []
      const { mediaLibraryService } = await loadMediaLibraryService()

      for (const { mediaId, handle } of relinks) {
        try {
          const updated = await mediaLibraryService.relinkMediaHandle(mediaId, handle)
          applySuccessfulRelink(set, get, mediaId, updated)
          success.push(mediaId)
        } catch (error) {
          logger.error(`[relinkMediaBatch] error for ${mediaId}:`, error)
          failed.push(mediaId)
        }
      }

      if (success.length > 0) {
        get().showNotification({
          type: failed.length > 0 ? 'warning' : 'success',
          message: `Relinked ${success.length} file${success.length !== 1 ? 's' : ''}${failed.length > 0 ? `, ${failed.length} failed` : ''}`,
        })
      } else if (failed.length > 0) {
        get().showNotification({
          type: 'error',
          message: `Failed to relink ${failed.length} file${failed.length !== 1 ? 's' : ''}`,
        })
      }

      return { success, failed }
    },

    relinkMediaPath: async (mediaId, info) => {
      try {
        const { mediaLibraryService } = await loadMediaLibraryService()
        const updated = await mediaLibraryService.relinkMediaPath(mediaId, info)
        applySuccessfulRelink(set, get, mediaId, updated)
        get().showNotification({
          type: 'success',
          message: `"${updated.fileName}" relinked successfully`,
        })
        return true
      } catch (error) {
        logger.error(`[relinkMediaPath] error:`, error)
        get().showNotification({
          type: 'error',
          message: error instanceof Error ? error.message : 'Failed to relink file',
        })
        return false
      }
    },

    relinkMediaPathBatch: async (relinks) => {
      const success: string[] = []
      const failed: string[] = []
      const { mediaLibraryService } = await loadMediaLibraryService()

      for (const { mediaId, info } of relinks) {
        try {
          const updated = await mediaLibraryService.relinkMediaPath(mediaId, info)
          applySuccessfulRelink(set, get, mediaId, updated)
          success.push(mediaId)
        } catch (error) {
          logger.error(`[relinkMediaPathBatch] error for ${mediaId}:`, error)
          failed.push(mediaId)
        }
      }

      if (success.length > 0) {
        get().showNotification({
          type: failed.length > 0 ? 'warning' : 'success',
          message: `Relinked ${success.length} file${success.length !== 1 ? 's' : ''}${failed.length > 0 ? `, ${failed.length} failed` : ''}`,
        })
      } else if (failed.length > 0) {
        get().showNotification({
          type: 'error',
          message: `Failed to relink ${failed.length} file${failed.length !== 1 ? 's' : ''}`,
        })
      }

      return { success, failed }
    },

    relinkMissingMediaFromFolder: async (dirPath, targets) => {
      const files = getHostBridge()?.files
      if (!files) {
        return { matched: 0, success: [], failed: [] }
      }
      const state = get()
      const itemsToMatch =
        targets ??
        Array.from(state.brokenMediaInfo.values()).map((info) => ({
          mediaId: info.mediaId,
          fileName: info.fileName,
        }))
      if (itemsToMatch.length === 0) {
        return { matched: 0, success: [], failed: [] }
      }
      const fileNames = Array.from(new Set(itemsToMatch.map((item) => item.fileName)))
      const matches = await files.scanFolderForMedia(dirPath, fileNames)
      const relinks: Array<{
        mediaId: string
        info: { path: string; name: string; size: number; mtimeMs: number }
      }> = []
      for (const item of itemsToMatch) {
        const hit =
          matches[item.fileName] ??
          matches[item.fileName.toLowerCase()] ??
          Object.entries(matches).find(
            ([name]) => name.toLowerCase() === item.fileName.toLowerCase(),
          )?.[1]
        if (hit) {
          relinks.push({ mediaId: item.mediaId, info: hit })
        }
      }
      if (relinks.length === 0) {
        return { matched: 0, success: [], failed: [] }
      }
      const { success, failed } = await get().relinkMediaPathBatch(relinks)
      return { matched: relinks.length, success, failed }
    },

    openMissingMediaDialog: () => set({ showMissingMediaDialog: true }),
    closeMissingMediaDialog: () => set({ showMissingMediaDialog: false }),

    setOrphanedClips: (clips: OrphanedClipInfo[]) => set({ orphanedClips: clips }),
    clearOrphanedClips: () => set({ orphanedClips: [] }),
    openOrphanedClipsDialog: () => set({ showOrphanedClipsDialog: true }),
    closeOrphanedClipsDialog: () => set({ showOrphanedClipsDialog: false }),

    relinkOrphanedClip: async (itemId: string, newMediaId: string) => {
      try {
        const { mediaLibraryService } = await loadMediaLibraryService()
        const newMedia = await mediaLibraryService.getMedia(newMediaId)
        if (!newMedia) {
          logger.error(`[relinkOrphanedClip] Media not found: ${newMediaId}`)
          get().showNotification({
            type: 'error',
            message: 'Selected media not found',
          })
          return false
        }

        const targetItemIds = getOrphanedRelinkTargetIds(itemId, newMediaId)
        if (targetItemIds.length === 0) {
          return false
        }

        const alreadyRelinked = targetItemIds.every((targetItemId) => {
          const item = getMediaRelinkingTimelineActions()?.getItemsState().itemById[targetItemId]
          return item?.mediaId === newMediaId
        })

        if (alreadyRelinked) {
          set((state) => ({
            orphanedClips: state.orphanedClips.filter((o) => !targetItemIds.includes(o.itemId)),
          }))
          return true
        }

        const timelineActions = getMediaRelinkingTimelineActions()
        if (!timelineActions) {
          logger.error('[relinkOrphanedClip] Timeline relinking actions are not registered')
          get().showNotification({
            type: 'error',
            message: 'Timeline actions are unavailable',
          })
          return false
        }
        const updates = buildOrphanedClipRelinkUpdates(newMedia, timelineActions.getFps())
        const existingTargetIds = targetItemIds.filter(
          (targetItemId) => timelineActions.getItemsState().itemById[targetItemId] !== undefined,
        )
        const relinkedItemIds =
          existingTargetIds.length > 0 && timelineActions.updateProjectItems
            ? timelineActions.updateProjectItems(
                existingTargetIds.map((targetItemId) => ({ itemId: targetItemId, updates })),
              )
              ? existingTargetIds
              : []
            : targetItemIds.filter((targetItemId) =>
                timelineActions.updateProjectItem(targetItemId, updates),
              )

        if (relinkedItemIds.length === 0) {
          get().showNotification({
            type: 'error',
            message: 'Clip not found',
          })
          return false
        }

        logger.debug(`[relinkOrphanedClip] Relinked clip ${itemId} to media ${newMediaId}`, {
          relinkedItemIds,
        })

        set((state) => ({
          orphanedClips: state.orphanedClips.filter((o) => !relinkedItemIds.includes(o.itemId)),
        }))

        get().showNotification({
          type: 'success',
          message:
            relinkedItemIds.length > 1
              ? `Linked clips relinked to "${newMedia.fileName}"`
              : `Clip relinked to "${newMedia.fileName}"`,
        })

        return true
      } catch (error) {
        logger.error(`[relinkOrphanedClip] error:`, error)
        get().showNotification({
          type: 'error',
          message: error instanceof Error ? error.message : 'Failed to relink clip',
        })
        return false
      }
    },

    removeOrphanedClips: (itemIds: string[]) => {
      try {
        const targetItemIds = getOrphanedRemovalTargetIds(itemIds)
        const timelineActions = getMediaRelinkingTimelineActions()
        if (!timelineActions) {
          logger.error('[removeOrphanedClips] Timeline relinking actions are not registered')
          get().showNotification({
            type: 'error',
            message: 'Timeline actions are unavailable',
          })
          return
        }
        timelineActions.removeProjectItems(targetItemIds)

        set((state) => ({
          orphanedClips: state.orphanedClips.filter((o) => !itemIds.includes(o.itemId)),
        }))

        get().showNotification({
          type: 'info',
          message: `Removed ${itemIds.length} orphaned clip${itemIds.length !== 1 ? 's' : ''}`,
        })
      } catch (error) {
        logger.error(`[removeOrphanedClips] error:`, error)
      }
    },
  }
}
