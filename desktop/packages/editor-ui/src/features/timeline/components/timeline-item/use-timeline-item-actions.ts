import { useCallback, useState } from 'react'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import type { TimelineItem as TimelineItemType } from '@/types/timeline'
import type { AnimatableProperty } from '@/types/keyframe'
import type { MediaTranscriptModel } from '@/types/storage'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { useClearKeyframesDialogStore } from '@/shared/state/clear-keyframes-dialog'
import { useTtsGenerateDialogStore } from '@/shared/state/tts-generate-dialog'
import { getTextItemPlainText } from '@/shared/utils/text-item-spans'
import { generateCaptionItemsForClip } from '@/features/timeline/deps/media-transcription-service'
import type { CaptionGenerationCallbacks } from './transcribe-dialog-controller'
import { joinItems, removeItems, rippleDeleteItems } from '../../stores/actions'
import { useItemsStore } from '../../stores/items-store'
import {
  insertFreezeFrame,
  linkItems,
  reverseItems,
  unlinkItems,
} from '../../stores/actions/item-actions'
import {
  createPreComp,
  dissolvePreComp,
  openComposition,
  openItemsInMotion,
} from '../../stores/actions/composition-actions'
import { useCompositionsStore } from '../../stores/compositions-store'
import { useSilenceRemovalDialogStore } from '../../stores/silence-removal-dialog-store'
import { canJoinMultipleItems } from '../../utils/clip-utils'
import { canLinkSelection, hasLinkedItems } from '../../utils/linked-items'
import { useBentoLayoutDialogStore } from '../bento-layout-dialog-store'
import { createLogger } from '@/shared/logging/logger'
import { launchFillerRemoval } from '@/studio/transcription/filler-removal-launcher'

const logger = createLogger('UseTimelineItemActions')

interface SelectionCapabilities {
  canJoin: boolean
  canLink: boolean
  canUnlink: boolean
}

let cachedSelectionIds: string[] | null = null
let cachedSelectionItems: TimelineItemType[] | null = null
let cachedSelectionCapabilities: SelectionCapabilities = {
  canJoin: false,
  canLink: false,
  canUnlink: false,
}

function getSelectionCapabilities(): SelectionCapabilities {
  const selectedItemIds = useSelectionStore.getState().selectedItemIds
  const itemsState = useItemsStore.getState()
  const items = itemsState.items

  if (selectedItemIds === cachedSelectionIds && items === cachedSelectionItems) {
    return cachedSelectionCapabilities
  }

  const selectedItems = selectedItemIds
    .map((id) => itemsState.itemById[id])
    .filter((candidate): candidate is TimelineItemType => candidate !== undefined)

  cachedSelectionIds = selectedItemIds
  cachedSelectionItems = items
  cachedSelectionCapabilities = {
    canJoin: selectedItems.length >= 2 && canJoinMultipleItems(selectedItems),
    canLink: selectedItemIds.length >= 2 && canLinkSelection(items, selectedItemIds),
    canUnlink:
      selectedItemIds.length > 0 && selectedItemIds.some((id) => hasLinkedItems(items, id)),
  }

  return cachedSelectionCapabilities
}

interface UseTimelineItemActionsParams {
  item: TimelineItemType
  isBroken: boolean
  leftNeighbor: TimelineItemType | null
  rightNeighbor: TimelineItemType | null
}

export function useTimelineItemActions({
  item,
  isBroken,
  leftNeighbor,
  rightNeighbor,
}: UseTimelineItemActionsParams) {
  const getCanJoinSelected = useCallback(() => getSelectionCapabilities().canJoin, [])

  const getCanLinkSelected = useCallback(() => getSelectionCapabilities().canLink, [])

  const getCanUnlinkSelected = useCallback(() => getSelectionCapabilities().canUnlink, [])

  const handleJoinSelected = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    if (selectedItemIds.length >= 2) {
      const itemById = useItemsStore.getState().itemById
      const selectedItems = selectedItemIds
        .map((id) => itemById[id])
        .filter((candidate): candidate is NonNullable<typeof candidate> => candidate !== undefined)
      if (canJoinMultipleItems(selectedItems)) {
        joinItems(selectedItemIds)
      }
    }
  }, [])

  const handleJoinLeft = useCallback(() => {
    if (leftNeighbor) {
      joinItems([leftNeighbor.id, item.id])
    }
  }, [leftNeighbor, item.id])

  const handleJoinRight = useCallback(() => {
    if (rightNeighbor) {
      joinItems([item.id, rightNeighbor.id])
    }
  }, [rightNeighbor, item.id])

  const handleDelete = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    if (selectedItemIds.length > 0) {
      removeItems(selectedItemIds)
    }
  }, [])

  const handleRippleDelete = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    if (selectedItemIds.length > 0) {
      rippleDeleteItems(selectedItemIds)
    }
  }, [])

  const handleLinkSelected = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    void linkItems(selectedItemIds)
  }, [])

  const handleUnlinkSelected = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    unlinkItems(selectedItemIds)
  }, [])

  const handleReverseSelected = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    reverseItems(selectedItemIds.length > 0 ? selectedItemIds : [item.id])
  }, [item.id])

  const handleClearAllKeyframes = useCallback(() => {
    useClearKeyframesDialogStore.getState().openClearAll([item.id])
  }, [item.id])

  const handleClearPropertyKeyframes = useCallback(
    (property: AnimatableProperty) => {
      useClearKeyframesDialogStore.getState().openClearProperty([item.id], property)
    },
    [item.id],
  )

  const handleBentoLayout = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    if (selectedItemIds.length < 2) {
      return
    }
    useBentoLayoutDialogStore.getState().open(selectedItemIds)
  }, [])

  const handleFreezeFrame = useCallback(() => {
    if (item.type !== 'video') {
      return
    }
    const { currentFrame } = usePlaybackStore.getState()
    void insertFreezeFrame(item.id, currentFrame)
  }, [item.id, item.type])

  const textContent = item.type === 'text' ? getTextItemPlainText(item) : ''
  const hasSpeakableText = textContent.trim().length > 0

  const handleGenerateAudioFromText = useCallback(() => {
    if (!hasSpeakableText) {
      return
    }
    useTtsGenerateDialogStore.getState().open(textContent, item.id)
  }, [hasSpeakableText, item.id, textContent])

  const handleCaptionGeneration = useCallback(
    (
      model: MediaTranscriptModel,
      options?: {
        forceTranscription?: boolean
        replaceExisting?: boolean
        language?: string
        onSuccess?: () => void
        onError?: (error: unknown) => void
      },
    ) => {
      if ((item.type !== 'video' && item.type !== 'audio') || !item.mediaId || isBroken) {
        return
      }

      void generateCaptionItemsForClip(item.mediaId, item.id, { model, ...options })
    },
    [item.id, item.mediaId, item.type, isBroken],
  )

  const handleCaptionsFromDialog = useCallback(
    (
      values: {
        model: MediaTranscriptModel
        language: string
      },
      hasExistingCaptions: boolean,
      callbacks?: CaptionGenerationCallbacks,
    ) => {
      handleCaptionGeneration(values.model, {
        forceTranscription: true,
        replaceExisting: hasExistingCaptions,
        language: values.language,
        onSuccess: callbacks?.onSuccess,
        onError: callbacks?.onError,
      })
    },
    [handleCaptionGeneration],
  )

  const isCompositionItem =
    item.type === 'composition' || (item.type === 'audio' && !!item.compositionId)
  const compositionId = item.compositionId
  const itemLabel = item.label
  const isMotionCompositionItem = useCompositionsStore((s) =>
    isCompositionItem && compositionId
      ? s.compositionById[compositionId]?.editorKind === 'composite-2d'
      : false,
  )

  const handleCreatePreComp = useCallback(() => {
    const ids = useSelectionStore.getState().selectedItemIds
    createPreComp(undefined, ids)
  }, [])

  const handleOpenInMotion = useCallback(() => {
    if (isMotionCompositionItem && compositionId) {
      openComposition(compositionId, itemLabel, item.id)
      return
    }
    const ids = useSelectionStore.getState().selectedItemIds
    openItemsInMotion(ids.length > 0 ? ids : [item.id])
  }, [isMotionCompositionItem, compositionId, itemLabel, item.id])

  const handleEnterComposition = useCallback(() => {
    if (!isCompositionItem || !compositionId) {
      return
    }

    openComposition(compositionId, itemLabel, item.id)
  }, [isCompositionItem, compositionId, itemLabel, item.id])

  const handleDissolveComposition = useCallback(() => {
    if (!isCompositionItem) {
      return
    }

    dissolvePreComp(item.id)
  }, [isCompositionItem, item.id])

  const [isRemovingFillers, setIsRemovingFillers] = useState(false)

  const handleRemoveSilence = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    const targetIds = selectedItemIds.length > 0 ? selectedItemIds : [item.id]
    const targetItems = targetIds
      .map((id) => useItemsStore.getState().itemById[id])
      .filter(
        (candidate): candidate is TimelineItemType =>
          candidate !== undefined &&
          (candidate.type === 'video' || candidate.type === 'audio') &&
          !!candidate.mediaId,
      )

    if (targetItems.length === 0) {
      toast.info(i18n.t('timeline.itemActions.selectAvClipFirst'))
      return
    }

    useSilenceRemovalDialogStore.getState().open({
      itemIds: targetItems.map((target) => target.id),
    })
  }, [item.id])

  const handleRemoveFillers = useCallback(() => {
    const selectedItemIds = useSelectionStore.getState().selectedItemIds
    const targetIds = selectedItemIds.length > 0 ? selectedItemIds : [item.id]
    const targetItems = targetIds
      .map((id) => useItemsStore.getState().itemById[id])
      .filter(
        (candidate): candidate is TimelineItemType =>
          candidate !== undefined &&
          (candidate.type === 'video' || candidate.type === 'audio') &&
          !!candidate.mediaId,
      )

    if (targetItems.length === 0) {
      toast.info(i18n.t('timeline.itemActions.selectAvClipFirst'))
      return
    }

    const run = async () => {
      setIsRemovingFillers(true)
      try {
        const targetItemIds = targetItems.map((target) => target.id)
        await launchFillerRemoval(targetItemIds)
      } catch (error) {
        logger.warn('Remove filler words failed', error)
        toast.error(
          error instanceof Error
            ? error.message
            : i18n.t('timeline.fillerRemoval.toastPreviewFailed'),
        )
      } finally {
        setIsRemovingFillers(false)
      }
    }

    void run()
  }, [item.id])

  return {
    getCanJoinSelected,
    getCanLinkSelected,
    getCanUnlinkSelected,
    hasSpeakableText,
    isRemovingFillers,
    isCompositionItem,
    isMotionCompositionItem,
    handleJoinSelected,
    handleJoinLeft,
    handleJoinRight,
    handleDelete,
    handleRippleDelete,
    handleLinkSelected,
    handleUnlinkSelected,
    handleReverseSelected,
    handleClearAllKeyframes,
    handleClearPropertyKeyframes,
    handleBentoLayout,
    handleFreezeFrame,
    handleGenerateAudioFromText,
    handleCaptionsFromDialog,
    handleCreatePreComp,
    handleOpenInMotion,
    handleEnterComposition,
    handleDissolveComposition,
    handleRemoveSilence,
    handleRemoveFillers,
  }
}
