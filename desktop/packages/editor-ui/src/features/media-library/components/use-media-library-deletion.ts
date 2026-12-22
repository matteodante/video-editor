import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { createLogger } from '@/shared/logging/logger'
import { useEditorExtensions } from '@/extensions'
import {
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  getMediaDeletionImpact,
  removeProjectItems,
  resetSkiesUsingMedia,
  saveTimeline,
  useSequencesStore,
} from '@/features/media-library/deps/timeline-stores'

const logger = createLogger('MediaLibrary')

interface PendingLibraryDeletion {
  mediaIds: string[]
  compositionIds: string[]
}

interface UseMediaLibraryDeletionParams {
  containerRef: React.RefObject<HTMLDivElement | null>
  selectedMediaIds: string[]
  selectedCompositionIds: string[]
  selectedAssetCount: number
  currentProjectId: string | null
  clearSelection: () => void
  deleteMediaBatch: (mediaIds: string[]) => Promise<void>
}

export function useMediaLibraryDeletion({
  containerRef,
  selectedMediaIds,
  selectedCompositionIds,
  selectedAssetCount,
  currentProjectId,
  clearSelection,
  deleteMediaBatch,
}: UseMediaLibraryDeletionParams) {
  const { t, i18n } = useTranslation()
  const isFocusedRef = useRef(false)
  const [showDeleteDialog, setShowDeleteDialog] = useState(false)
  const [pendingDeletion, setPendingDeletion] = useState<PendingLibraryDeletion>({
    mediaIds: [],
    compositionIds: [],
  })

  const deleteAssetCount = pendingDeletion.mediaIds.length + pendingDeletion.compositionIds.length
  const isMediaOnlyDeletion =
    pendingDeletion.mediaIds.length > 0 && pendingDeletion.compositionIds.length === 0

  useEffect(() => {
    const handleMouseDown = (event: MouseEvent) => {
      isFocusedRef.current = !!containerRef.current?.contains(event.target as Node)
    }

    document.addEventListener('mousedown', handleMouseDown, true)
    return () => {
      document.removeEventListener('mousedown', handleMouseDown, true)
    }
  }, [containerRef, isFocusedRef])

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Delete') return

      if (!isFocusedRef.current) return

      if (selectedAssetCount === 0) return

      if (showDeleteDialog) return

      const target = event.target as HTMLElement
      if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) {
        return
      }

      event.preventDefault()
      setPendingDeletion({
        mediaIds: [...selectedMediaIds],
        compositionIds: [...selectedCompositionIds],
      })
      setShowDeleteDialog(true)
    }

    document.addEventListener('keydown', handleKeyDown)

    return () => {
      document.removeEventListener('keydown', handleKeyDown)
    }
  }, [isFocusedRef, selectedAssetCount, selectedCompositionIds, selectedMediaIds, showDeleteDialog])

  const deleteSummary = useMemo(() => {
    const parts: string[] = []
    if (pendingDeletion.mediaIds.length > 0) {
      parts.push(t('media.library.mediaItemsCount', { count: pendingDeletion.mediaIds.length }))
    }
    if (pendingDeletion.compositionIds.length > 0) {
      const isTopLevelSequence = useSequencesStore.getState().isTopLevelSequence
      let sequenceCount = 0
      let compoundClipCount = 0
      for (const id of pendingDeletion.compositionIds) {
        if (isTopLevelSequence(id)) sequenceCount++
        else compoundClipCount++
      }
      if (sequenceCount > 0) {
        parts.push(t('media.library.sequencesCount', { count: sequenceCount }))
      }
      if (compoundClipCount > 0) {
        parts.push(t('media.library.compoundClipsCount', { count: compoundClipCount }))
      }
    }
    return new Intl.ListFormat(i18n.language, { style: 'long', type: 'conjunction' }).format(parts)
  }, [pendingDeletion.compositionIds, pendingDeletion.mediaIds.length, i18n.language, t])

  const affectedMediaImpact = useMemo(
    () =>
      pendingDeletion.mediaIds.length > 0
        ? getMediaDeletionImpact(pendingDeletion.mediaIds)
        : { itemIds: [], rootReferenceCount: 0, nestedReferenceCount: 0, totalReferenceCount: 0 },
    [pendingDeletion.mediaIds],
  )
  const compoundClipDeleteImpact = useMemo(
    () =>
      pendingDeletion.compositionIds.length > 0
        ? getCompoundClipDeletionImpact(pendingDeletion.compositionIds)
        : { rootReferenceCount: 0, nestedReferenceCount: 0, totalReferenceCount: 0 },
    [pendingDeletion.compositionIds],
  )
  const affectedAssetInstanceCount =
    affectedMediaImpact.totalReferenceCount + compoundClipDeleteImpact.totalReferenceCount

  const handleDeleteSelected = () => {
    if (selectedAssetCount === 0) return
    setPendingDeletion({
      mediaIds: [...selectedMediaIds],
      compositionIds: [...selectedCompositionIds],
    })
    setShowDeleteDialog(true)
  }

  const mediaLifecycle = useEditorExtensions().mediaLifecycle
  const useDeletionWarningCount = mediaLifecycle?.useDeletionWarningCount
  const shadowPieceCount = useDeletionWarningCount ? useDeletionWarningCount(pendingDeletion.mediaIds) : 0

  const handleConfirmDelete = async () => {
    if (shadowPieceCount === null) return
    setShowDeleteDialog(false)
    try {
      const removedItems = removeProjectItems(affectedMediaImpact.itemIds)
      const resetSkies = await resetSkiesUsingMedia(pendingDeletion.mediaIds)
      if ((removedItems || resetSkies) && currentProjectId) {
        await saveTimeline(currentProjectId)
      }

      if (pendingDeletion.mediaIds.length > 0) {
        const runDelete = () => deleteMediaBatch(pendingDeletion.mediaIds)
        if (mediaLifecycle?.withDeletionApproved) {
          await mediaLifecycle.withDeletionApproved(pendingDeletion.mediaIds, runDelete)
        } else {
          await runDelete()
        }
      }

      if (pendingDeletion.compositionIds.length > 0) {
        deleteCompoundClips(pendingDeletion.compositionIds)
      }

      clearSelection()
      setPendingDeletion({ mediaIds: [], compositionIds: [] })
    } catch (error) {
      logger.error('Delete failed:', error)
      setPendingDeletion({ mediaIds: [], compositionIds: [] })
    }
  }

  return {
    showDeleteDialog,
    setShowDeleteDialog,
    pendingDeletion,
    setPendingDeletion,
    deleteAssetCount,
    isMediaOnlyDeletion,
    shadowPieceCount,
    deleteSummary,
    affectedAssetInstanceCount,
    handleDeleteSelected,
    handleConfirmDelete,
  }
}
