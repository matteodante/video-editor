import type { TimelineItem as TimelineItemType } from '@/types/timeline'
import type { AnimatableProperty, PropertyKeyframes } from '@/types/keyframe'
import type { SceneDetectionMethod, VerificationModel } from '@/features/timeline/deps/analysis'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { isReversingVideoRefused } from '../../stores/actions/item-actions'
import { markBeatsFromMenu } from '@/studio/beats/menu-action'
import type { CaptionDialogState } from './use-caption-dialog-state'
import type { ItemContextMenuProps } from './item-context-menu'

export type TimelineItemContextMenuProps = Omit<ItemContextMenuProps, 'children'>

export interface TimelineItemContextMenuParams {
  item: TimelineItemType
  trackLocked: boolean
  isBroken: boolean
  isSelected: boolean
  hasSpeakableText: boolean
  hasGeneratedCaptions: boolean
  keyframedProperties: PropertyKeyframes[]
  closerEdge: 'left' | 'right' | null
  hasJoinableLeft: boolean
  hasJoinableRight: boolean
  reverseMenuShowsUnreverse: boolean
  isRemovingFillers: boolean
  isCompositionItem: boolean
  isMotionCompositionItem?: boolean
  isSceneDetectionActive: boolean
  caption: CaptionDialogState
  getCanJoinSelected: () => boolean
  getCanLinkSelected: () => boolean
  getCanUnlinkSelected: () => boolean
  handleJoinSelected: () => void
  handleJoinLeft: () => void
  handleJoinRight: () => void
  handleLinkSelected: () => void
  handleUnlinkSelected: () => void
  handleClearAllKeyframes: () => void
  handleClearPropertyKeyframes: (property: AnimatableProperty) => void
  handleBentoLayout: () => void
  handleReverseSelected: () => void
  handleFreezeFrame: () => void
  handleGenerateAudioFromText: () => void
  handleRemoveSilence: () => void
  handleRemoveFillers: () => void
  handleCreatePreComp: () => void
  handleOpenInMotion?: () => void
  handleEnterComposition: () => void
  handleDissolveComposition: () => void
  handleDetectScenes: (method: SceneDetectionMethod, verificationModel?: VerificationModel) => void
  handleRippleDelete: () => void
  handleDelete: () => void
}

export function buildTimelineItemContextMenuProps({
  item,
  trackLocked,
  isBroken,
  isSelected,
  hasSpeakableText,
  hasGeneratedCaptions,
  keyframedProperties,
  closerEdge,
  hasJoinableLeft,
  hasJoinableRight,
  reverseMenuShowsUnreverse,
  isRemovingFillers,
  isCompositionItem,
  isMotionCompositionItem,
  isSceneDetectionActive,
  caption,
  getCanJoinSelected,
  getCanLinkSelected,
  getCanUnlinkSelected,
  handleJoinSelected,
  handleJoinLeft,
  handleJoinRight,
  handleLinkSelected,
  handleUnlinkSelected,
  handleClearAllKeyframes,
  handleClearPropertyKeyframes,
  handleBentoLayout,
  handleReverseSelected,
  handleFreezeFrame,
  handleGenerateAudioFromText,
  handleRemoveSilence,
  handleRemoveFillers,
  handleCreatePreComp,
  handleOpenInMotion,
  handleEnterComposition,
  handleDissolveComposition,
  handleDetectScenes,
  handleRippleDelete,
  handleDelete,
}: TimelineItemContextMenuParams): TimelineItemContextMenuProps {
  return {
    trackLocked,
    joinActions: {
      canJoinSelected: getCanJoinSelected(),
      hasJoinableLeft,
      hasJoinableRight,
      closerEdge,
      onJoinSelected: handleJoinSelected,
      onJoinLeft: handleJoinLeft,
      onJoinRight: handleJoinRight,
    },
    linkActions: {
      canLinkSelected: getCanLinkSelected(),
      canUnlinkSelected: getCanUnlinkSelected(),
      onLinkSelected: handleLinkSelected,
      onUnlinkSelected: handleUnlinkSelected,
    },
    keyframeActions: {
      keyframedProperties,
      onClearAllKeyframes: handleClearAllKeyframes,
      onClearPropertyKeyframes: handleClearPropertyKeyframes,
    },
    layoutActions: {
      onBentoLayout: handleBentoLayout,
    },
    mediaActions: {
      canReverse: item.type === 'video' || item.type === 'audio',
      isReversed: reverseMenuShowsUnreverse,
      // What the reverse action reverses: the selection, or this clip when nothing is selected.
      reverseRefused: (() => {
        const selectedItemIds = useSelectionStore.getState().selectedItemIds
        return isReversingVideoRefused(selectedItemIds.length > 0 ? selectedItemIds : [item.id])
      })(),
      onReverse: handleReverseSelected,
      isVideoItem: item.type === 'video',
      playheadInBounds: (() => {
        const frame = usePlaybackStore.getState().currentFrame
        return frame > item.from && frame < item.from + item.durationInFrames
      })(),
      onFreezeFrame: handleFreezeFrame,
      isTextItem: item.type === 'text' && hasSpeakableText,
      onGenerateAudioFromText: handleGenerateAudioFromText,
      canRemoveSilence:
        (item.type === 'video' || item.type === 'audio') && !!item.mediaId && !isBroken,
      onRemoveSilence: handleRemoveSilence,
      canMarkBeats: (item.type === 'video' || item.type === 'audio') && !!item.mediaId && !isBroken,
      onMarkBeats: () => void markBeatsFromMenu(item.id),
      canRemoveFillers:
        (item.type === 'video' || item.type === 'audio') && !!item.mediaId && !isBroken,
      isRemovingFillers,
      onRemoveFillers: handleRemoveFillers,
      proxyMediaId: item.type === 'video' && !isBroken ? (item.mediaId ?? null) : null,
    },
    captionActions: {
      canManageCaptions: caption.canManageCaptions,
      hasCaptions: hasGeneratedCaptions,
      isGeneratingCaptions:
        caption.transcriptStatus === 'queued' || caption.transcriptStatus === 'transcribing',
      onGenerateCaptions: caption.handleGenerateCaptions,
      canExtractEmbeddedSubtitles: caption.canExtractEmbeddedSubtitles,
      onExtractEmbeddedSubtitles: caption.handleExtractEmbeddedSubtitles,
      canConsolidateCaptionsToSegment: caption.hasConsolidatablePerCueCaptions,
      onConsolidateCaptionsToSegment: caption.handleConsolidateCaptionsToSegment,
    },
    compositionActions: {
      isCompositionItem,
      isMotionCompositionItem,
      canOpenInMotion: isSelected && !isMotionCompositionItem,
      onOpenInMotion: handleOpenInMotion,
      onEnterComposition: handleEnterComposition,
      onDissolveComposition: handleDissolveComposition,
      canCreatePreComp: isSelected,
      onCreatePreComp: handleCreatePreComp,
    },
    sceneDetectionActions: {
      canDetectScenes: item.type === 'video' && !!item.mediaId && !isBroken,
      isDetectingScenes: isSceneDetectionActive,
      onDetectScenes: handleDetectScenes,
    },
    destructiveActions: {
      isSelected,
      onRippleDelete: handleRippleDelete,
      onDelete: handleDelete,
    },
    channelMapItemId:
      (item.type === 'audio' || (item.type === 'video' && !item.embeddedAudioMuted)) &&
      !!item.mediaId &&
      !isBroken
        ? item.id
        : undefined,
  }
}
