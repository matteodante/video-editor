import { useCallback, useMemo } from 'react'
import type { TimelineItem as TimelineItemType } from '@/types/timeline'
import type { PropertyKeyframes } from '@/types/keyframe'
import { useEditorStore } from '@/shared/state/editor'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useItemsStore } from '../../stores/items-store'
import {
  selectCaptionItemClipIds,
  selectReplaceableCaptionClipIds,
} from '../../stores/items-store-indexes'
import { useKeyframesStore } from '../../stores/keyframes-store'
import { useCompositionsStore } from '../../stores/compositions-store'
import { useCompositionNavigationStore } from '../../stores/composition-navigation-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import {
  countVisualCompositionWrappers,
  resolveSingleVideoMotionDelegate,
} from '../../stores/actions/edit/motion-speed-sync'
import {
  type TimelineItemOverlay,
  useTimelineItemOverlayStore,
} from '../../stores/timeline-item-overlay-store'
import { useCaptionDialogState, type CaptionDialogState } from './use-caption-dialog-state'
import { useAutoTranscriptCaptions } from './use-auto-transcript-captions'

const EMPTY_SEGMENT_OVERLAYS = [] as const
export const EMPTY_LINKED_ITEMS: TimelineItemType[] = []

const ITEM_COLOR_CLASSES: Partial<Record<TimelineItemType['type'], string>> = {
  video: 'bg-timeline-video border-timeline-video',
  audio: 'bg-timeline-audio border-timeline-audio',
  image: 'bg-timeline-image/30 border-timeline-image',
  text: 'bg-timeline-text/30 border-timeline-text',
  shape: 'bg-timeline-shape/30 border-timeline-shape',
  adjustment: 'bg-zinc-700/55 border-zinc-400/70',
  composition: 'bg-zinc-800/75 border-zinc-500/70',
}

export interface ItemMetadata {
  isBroken: boolean
  isLinked: boolean
  hasGeneratedCaptions: boolean
  linkedSelectionEnabled: boolean
  segmentOverlays: readonly TimelineItemOverlay[]
  keyframedProperties: PropertyKeyframes[]
  hasKeyframes: boolean
  hasMotion: boolean
  caption: CaptionDialogState
  reverseMenuShowsUnreverse: boolean
  itemColorClasses: string | undefined
  delegatedSpeed: number | undefined
}

export function useItemMetadata(item: TimelineItemType): ItemMetadata {
  const isBroken = useMediaLibraryStore(
    useCallback(
      (s) => {
        if (!item.mediaId) return false
        if (s.brokenMediaIds.includes(item.mediaId)) return true
        if (s.orphanedClips.some((o) => o.itemId === item.id)) return true
        return false
      },
      [item.mediaId, item.id],
    ),
  )
  const isLinked = useItemsStore(useCallback((s) => !!s.linkedItemsByItemId[item.id], [item.id]))
  const linkedItemsForCaptionOwnership = useItemsStore(
    useCallback((s) => s.linkedItemsByItemId[item.id] ?? EMPTY_LINKED_ITEMS, [item.id]),
  )
  const hasGeneratedCaptions = useItemsStore(
    useCallback(
      (s) => {
        const captionClipIds = selectCaptionItemClipIds(s)
        if (captionClipIds.has(item.id)) return true
        return linkedItemsForCaptionOwnership.some((linkedItem) =>
          captionClipIds.has(linkedItem.id),
        )
      },
      [item.id, linkedItemsForCaptionOwnership],
    ),
  )
  const hasReplaceableCaptions = useItemsStore(
    useCallback(
      (s) => {
        const captionClipIds = selectReplaceableCaptionClipIds(s)
        if (captionClipIds.has(item.id)) return true
        return linkedItemsForCaptionOwnership.some((linkedItem) =>
          captionClipIds.has(linkedItem.id),
        )
      },
      [item.id, linkedItemsForCaptionOwnership],
    ),
  )
  const linkedSelectionEnabled = useEditorStore((s) => s.linkedSelectionEnabled)
  const segmentOverlays = useTimelineItemOverlayStore(
    useCallback((s) => s.overlaysByItemId[item.id] ?? EMPTY_SEGMENT_OVERLAYS, [item.id]),
  )
  const itemKeyframes = useKeyframesStore(
    useCallback((s) => s.keyframesByItemId[item.id] ?? null, [item.id]),
  )
  const keyframedProperties = useMemo(
    () => itemKeyframes?.properties.filter((p) => p.keyframes.length > 0) ?? [],
    [itemKeyframes],
  )
  const hasKeyframes =
    keyframedProperties.length > 0 ||
    (itemKeyframes?.vectorProperties?.some((property) => property.keyframes.length > 0) ?? false)
  const hasMotion =
    (item.motionModifiers?.some((modifier) => modifier.enabled) ?? false) ||
    (item.motionLayers?.some((layer) => layer.enabled) ?? false) ||
    (item.effects?.some((effect) => effect.audioPulse?.enabled) ?? false) ||
    (item.type === 'text' &&
      item.textMotion !== undefined &&
      Object.values(item.textMotion).some((effect) => effect !== undefined))
  const caption = useCaptionDialogState({
    item,
    isBroken,
    linkedItemsForCaptionOwnership,
    hasGeneratedCaptions: hasReplaceableCaptions,
  })
  useAutoTranscriptCaptions({
    item,
    caption,
    hasGeneratedCaptions: hasReplaceableCaptions,
    isBroken,
  })
  const reverseMenuShowsUnreverse = useMemo(() => {
    if (item.type !== 'video' && item.type !== 'audio') {
      return false
    }

    const linkedItems =
      linkedItemsForCaptionOwnership.length > 0 ? linkedItemsForCaptionOwnership : [item]
    const reversibleItems = linkedItems.filter(
      (candidate) => candidate.type === 'video' || candidate.type === 'audio',
    )
    return (
      reversibleItems.length > 0 &&
      reversibleItems.every((candidate) => candidate.isReversed === true)
    )
  }, [item, linkedItemsForCaptionOwnership])
  const itemColorClasses = useMemo(
    () => ITEM_COLOR_CLASSES[item.type] ?? ITEM_COLOR_CLASSES.video,
    [item.type],
  )

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const timelineFps = useTimelineSettingsStore((s) => s.fps)
  const compositionId = item.type === 'composition' ? item.compositionId : null
  const compositionWrapperCount = useItemsStore(
    useCallback(
      (s) =>
        compositionId !== null ? countVisualCompositionWrappers(s.items, compositionId) : 0,
      [compositionId],
    ),
  )

  const delegatedSpeed = useCompositionsStore(
    useCallback(
      (s) => {
        if (item.type !== 'composition') return undefined
        const delegate = resolveSingleVideoMotionDelegate(
          item,
          s.compositionById,
          itemKeyframes ? { [item.id]: itemKeyframes } : {},
          {
            activeCompositionId,
            timelineFps,
            wrapperCount: compositionWrapperCount,
          },
        )
        return delegate ? (delegate.videoItem.speed ?? 1) : undefined
      },
      [item, itemKeyframes, activeCompositionId, timelineFps, compositionWrapperCount],
    ),
  )

  return {
    isBroken,
    isLinked,
    hasGeneratedCaptions,
    linkedSelectionEnabled,
    segmentOverlays,
    keyframedProperties,
    hasKeyframes,
    hasMotion,
    caption,
    reverseMenuShowsUnreverse,
    itemColorClasses,
    delegatedSpeed,
  }
}
