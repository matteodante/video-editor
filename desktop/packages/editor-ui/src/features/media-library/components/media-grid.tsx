import { useState, useMemo, useRef, useEffect, useCallback, memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Loader2, Upload, AlertTriangle } from 'lucide-react'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('MediaGrid')
import { GridMediaCard, ListMediaCard } from './media-card'
import { MediaDeletionNotices } from './media-deletion-notices'
import { useEditorExtensions } from '@/extensions'
import { useMediaLibraryStore, useFilteredMediaItems } from '../stores/media-library-store'
import type { MediaMetadata } from '@/types/storage'
import {
  getMediaDeletionImpact,
  removeProjectItems,
  resetSkiesUsingMedia,
  saveTimeline,
} from '@/features/media-library/deps/timeline-stores'
import { useEditorStore } from '@/shared/state/editor'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'

import { getMediaType } from '../utils/validation'
import { mediaSelectionRange, supportsSourceMonitor } from './media-grid-actions'
import { GRID_MIN_SIZE_PX, GRID_GAP_BY_SIZE } from './media-grid-constants'
import {
  showMediaFilePicker,
  getSupportedMediaFormatLabels,
} from '@/features/media-library/utils/media-file-picker'

interface MediaGridProps {
  onMediaSelect?: (mediaId: string) => void
  itemSize?: number
  items?: MediaMetadata[]
}

interface MediaGridBaseProps extends MediaGridProps {
  layout: 'grid' | 'list'
}

export const GridMediaGrid = memo(function GridMediaGrid(props: MediaGridProps) {
  return <MediaGridBase {...props} layout="grid" />
})

export const ListMediaGrid = memo(function ListMediaGrid(props: MediaGridProps) {
  return <MediaGridBase {...props} layout="list" />
})

const MediaGridBase = memo(function MediaGridBase({
  onMediaSelect,
  layout,
  itemSize = 3,
  items,
}: MediaGridBaseProps) {
  const { t } = useTranslation()
  const [showDeleteDialog, setShowDeleteDialog] = useState(false)
  const [mediaIdsToDelete, setMediaIdsToDelete] = useState<string[]>([])
  const lastSelectedIdRef = useRef<string | null>(null)

  const allFilteredItems = useFilteredMediaItems()
  const filteredItems = items ?? allFilteredItems
  const filteredItemsRef = useRef(filteredItems)
  const totalItems = useMediaLibraryStore((s) => s.mediaItems.length)
  const isLoading = useMediaLibraryStore((s) => s.isLoading)
  const selectedMediaIds = useMediaLibraryStore((s) => s.selectedMediaIds)
  const brokenMediaIds = useMediaLibraryStore((s) => s.brokenMediaIds)
  const deleteMedia = useMediaLibraryStore((s) => s.deleteMedia)
  const deleteMediaBatch = useMediaLibraryStore((s) => s.deleteMediaBatch)
  const relinkMedia = useMediaLibraryStore((s) => s.relinkMedia)
  const relinkMediaPath = useMediaLibraryStore((s) => s.relinkMediaPath)
  const importMedia = useMediaLibraryStore((s) => s.importMedia)
  const setSourcePreviewMediaId = useEditorStore((s) => s.setSourcePreviewMediaId)
  const selectedMediaIdSet = useMemo(() => new Set(selectedMediaIds), [selectedMediaIds])
  const brokenMediaIdSet = useMemo(() => new Set(brokenMediaIds), [brokenMediaIds])

  useEffect(() => {
    filteredItemsRef.current = filteredItems
  }, [filteredItems])

  const mediaLifecycle = useEditorExtensions().mediaLifecycle
  const useDeletionWarningCount = mediaLifecycle?.useDeletionWarningCount
  const DeletionWarningNotice = mediaLifecycle?.DeletionWarningNotice
  const shadowPieceCount = useDeletionWarningCount ? useDeletionWarningCount(mediaIdsToDelete) : 0

  const affectedMediaImpact = useMemo(
    () =>
      mediaIdsToDelete.length > 0
        ? getMediaDeletionImpact(mediaIdsToDelete)
        : { itemIds: [], rootReferenceCount: 0, nestedReferenceCount: 0, totalReferenceCount: 0 },
    [mediaIdsToDelete],
  )

  const handleCardSelect = useCallback(
    (mediaId: string, event?: React.MouseEvent) => {
      const currentFilteredItems = filteredItemsRef.current
      const mediaStore = useMediaLibraryStore.getState()

      if (event?.shiftKey && lastSelectedIdRef.current) {
        const anchor = lastSelectedIdRef.current
        const range = mediaSelectionRange(currentFilteredItems, anchor, mediaId)
        const additive = range.anchor === anchor && (event.ctrlKey || event.metaKey)
        mediaStore.setSelection({
          mediaIds: additive
            ? [...new Set([...mediaStore.selectedMediaIds, ...range.mediaIds])]
            : range.mediaIds,
          compositionIds: additive ? mediaStore.selectedCompositionIds : [],
        })
        lastSelectedIdRef.current = range.anchor
      } else if (event?.ctrlKey || event?.metaKey) {
        mediaStore.toggleMediaSelection(mediaId)
        lastSelectedIdRef.current = mediaId
      } else {
        mediaStore.setSelection({ mediaIds: [mediaId], compositionIds: [] })
        lastSelectedIdRef.current = mediaId
      }
      onMediaSelect?.(mediaId)
    },
    [onMediaSelect],
  )

  const handleCardDelete = useCallback((mediaIds: string[]) => {
    if (mediaIds.length === 0) return
    setMediaIdsToDelete(mediaIds)
    setShowDeleteDialog(true)
  }, [])

  const handleConfirmDelete = async () => {
    if (mediaIdsToDelete.length === 0 || shadowPieceCount === null) return

    setShowDeleteDialog(false)
    try {
      const removedItems = removeProjectItems(affectedMediaImpact.itemIds)
      const resetSkies = await resetSkiesUsingMedia(mediaIdsToDelete)
      const currentProjectId = useMediaLibraryStore.getState().currentProjectId
      if ((removedItems || resetSkies) && currentProjectId) {
        await saveTimeline(currentProjectId)
      }

      const runDelete = () =>
        mediaIdsToDelete.length === 1
          ? deleteMedia(mediaIdsToDelete[0]!)
          : deleteMediaBatch(mediaIdsToDelete)
      if (mediaLifecycle?.withDeletionApproved) {
        await mediaLifecycle.withDeletionApproved(mediaIdsToDelete, runDelete)
      } else {
        await runDelete()
      }
    } catch (error) {
      logger.error('Failed to delete media:', error)
    } finally {
      setMediaIdsToDelete([])
    }
  }

  const handleCancelDelete = useCallback(() => {
    setShowDeleteDialog(false)
    setMediaIdsToDelete([])
  }, [])

  const handleRelink = useCallback(
    async (mediaId: string) => {
      try {
        const files = typeof window !== 'undefined' ? window.editorHost?.files : undefined
        if (files) {
          const picked = await files.pickMediaFiles({ multiple: false })
          const first = picked[0]
          if (!first) return
          await relinkMediaPath(mediaId, first)
          return
        }
        const handles = await showMediaFilePicker({ multiple: false })
        const handle = handles[0]
        if (!handle) return
        await relinkMedia(mediaId, handle)
      } catch (error) {
        if (error instanceof Error && error.name !== 'AbortError') {
          logger.error('Failed to relink media:', error)
        }
      }
    },
    [relinkMedia, relinkMediaPath],
  )

  const handleEmptyStateClick = useCallback(async () => {
    try {
      await importMedia()
    } catch (error) {
      logger.error('Import failed:', error)
    }
  }, [importMedia])

  const cardHandlersById = useMemo(
    () =>
      new Map(
        filteredItems.map((media) => [
          media.id,
          {
            onSelect: (event: React.MouseEvent) => handleCardSelect(media.id, event),
            onDoubleClick: supportsSourceMonitor(getMediaType(media.mimeType))
              ? () => setSourcePreviewMediaId(media.id)
              : undefined,
            onDelete: (mediaIds: string[]) => handleCardDelete(mediaIds),
            onRelink: () => {
              void handleRelink(media.id)
            },
          },
        ]),
      ),
    [filteredItems, handleCardDelete, handleCardSelect, handleRelink, setSourcePreviewMediaId],
  )

  return (
    <div>
      {/* Content */}
      {!items && isLoading ? (
        <div className="flex items-center justify-center py-24">
          <div className="flex flex-col items-center gap-4">
            <div className="relative">
              <Loader2 className="w-12 h-12 animate-spin text-primary" />
            </div>
            <div className="text-center">
              <p className="text-sm font-mono text-foreground tracking-wider mb-1">
                {t('media.grid.loadingTitle')}
              </p>
              <p className="text-xs text-muted-foreground font-mono">
                {t('media.grid.loadingSubtitle')}
              </p>
            </div>
          </div>
        </div>
      ) : !items && filteredItems.length === 0 && totalItems > 0 ? (
        <div className="flex flex-col items-center gap-3 px-3 py-12 text-center text-sm text-muted-foreground">
          {t('media.grid.noMatches')}
          <button
            type="button"
            className="rounded-md border border-border px-3 py-1.5 text-foreground hover:bg-secondary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            onClick={() => {
              const store = useMediaLibraryStore.getState()
              store.setSearchQuery('')
              store.setFilterByType(null)
            }}
          >
            {t('media.grid.clearFilters')}
          </button>
        </div>
      ) : !items && filteredItems.length === 0 ? (
        <div className="flex items-center justify-center py-24">
          <button
            type="button"
            className="text-center max-w-md rounded-xl border border-dashed border-border/80 p-6 transition-colors hover:border-primary/60 hover:bg-secondary/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary"
            onClick={handleEmptyStateClick}
          >
            <div className="w-20 h-20 mx-auto mb-6 rounded-full border-2 border-dashed border-border flex items-center justify-center bg-secondary transition-colors">
              <Upload className="w-10 h-10 text-muted-foreground" />
            </div>
            <p className="text-base font-semibold text-foreground mb-2">
              {t('media.grid.emptyTitle')}
            </p>
            <p className="text-sm text-muted-foreground font-light mb-4">
              {t('media.grid.emptyHint')}
            </p>
            <span className="inline-flex items-center justify-center rounded-md bg-primary px-3 py-1.5 text-sm font-medium text-primary-foreground mb-4">
              {t('media.grid.importButton')}
            </span>
            <div className="flex flex-wrap justify-center gap-2">
              {getSupportedMediaFormatLabels().map((label) => (
                <span
                  key={label}
                  className="px-2 py-0.5 bg-secondary border border-border rounded text-xs font-mono text-muted-foreground"
                >
                  {label}
                </span>
              ))}
            </div>
          </button>
        </div>
      ) : (
        <div
          className={
            layout === 'grid'
              ? `grid ${GRID_GAP_BY_SIZE[itemSize] ?? GRID_GAP_BY_SIZE[3]}`
              : 'space-y-1'
          }
          style={
            layout === 'grid'
              ? {
                  gridTemplateColumns: `repeat(auto-fill, minmax(min(${GRID_MIN_SIZE_PX[itemSize] ?? GRID_MIN_SIZE_PX[3]}px, 100%), 1fr))`,
                }
              : undefined
          }
        >
          {filteredItems.map((media) => {
            const handlers = cardHandlersById.get(media.id)
            const Card = layout === 'grid' ? GridMediaCard : ListMediaCard

            return (
              <div key={media.id} data-media-id={media.id}>
                <Card
                  media={media}
                  selected={selectedMediaIdSet.has(media.id)}
                  isBroken={brokenMediaIdSet.has(media.id)}
                  onSelect={handlers?.onSelect}
                  onDoubleClick={handlers?.onDoubleClick}
                  onDelete={handlers?.onDelete}
                  onRelink={handlers?.onRelink}
                />
              </div>
            )
          })}
        </div>
      )}

      {/* Delete confirmation dialog with timeline warning */}
      <AlertDialog open={showDeleteDialog} onOpenChange={(open) => !open && handleCancelDelete()}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {mediaIdsToDelete.length > 1
                ? t('media.deleteDialog.titleMultiple', { count: mediaIdsToDelete.length })
                : t('media.deleteDialog.titleSingle')}
            </AlertDialogTitle>
            <AlertDialogDescription asChild>
              <div className="space-y-3">
                <p>
                  {mediaIdsToDelete.length > 1
                    ? t('media.deleteDialog.bodyMultiple', { count: mediaIdsToDelete.length })
                    : t('media.deleteDialog.bodySingle', {
                        name:
                          filteredItems.find((m) => m.id === mediaIdsToDelete[0])?.fileName ?? '',
                      })}
                </p>
                <MediaDeletionNotices mediaIds={mediaIdsToDelete} />
                {DeletionWarningNotice ? <DeletionWarningNotice count={shadowPieceCount} /> : null}
                {affectedMediaImpact.totalReferenceCount > 0 && (
                  <div className="flex items-start gap-2 p-3 bg-yellow-500/10 border border-yellow-500/30 rounded-md">
                    <AlertTriangle className="w-4 h-4 text-yellow-500 flex-shrink-0 mt-0.5" />
                    <div className="text-sm text-yellow-600 dark:text-yellow-400">
                      <p className="font-medium">{t('media.deleteDialog.timelineClipsRemoved')}</p>
                      <p className="text-xs mt-1 text-yellow-600/80 dark:text-yellow-400/80">
                        {t('media.deleteDialog.timelineClipsDetail', {
                          count: affectedMediaImpact.totalReferenceCount,
                        })}
                      </p>
                    </div>
                  </div>
                )}
              </div>
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={handleCancelDelete}>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              onClick={handleConfirmDelete}
              disabled={shadowPieceCount === null}
              className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
            >
              {affectedMediaImpact.totalReferenceCount > 0
                ? t('media.deleteDialog.confirmWithClips', {
                    count: affectedMediaImpact.totalReferenceCount,
                  })
                : t('common.delete')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
})
