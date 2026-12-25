import type { TimelineItem as TimelineItemType } from '@/types/timeline'

export interface TimelineItemCompareProps {
  item: TimelineItemType
  timelineDuration?: number
  trackLocked?: boolean
  trackHidden?: boolean
  isCompactWidth: boolean
  isDetailEligible: boolean
  onHoverChange?: (itemId: string, hovered: boolean) => void
}

export function areTimelineItemPropsEqual(
  prevProps: TimelineItemCompareProps,
  nextProps: TimelineItemCompareProps,
): boolean {
  const prevItem = prevProps.item
  const nextItem = nextProps.item

  const prevIsMask = prevItem.type === 'shape' ? prevItem.isMask : undefined
  const nextIsMask = nextItem.type === 'shape' ? nextItem.isMask : undefined

  return (
    prevItem.id === nextItem.id &&
    prevItem.from === nextItem.from &&
    prevItem.durationInFrames === nextItem.durationInFrames &&
    prevItem.trackId === nextItem.trackId &&
    prevItem.type === nextItem.type &&
    prevItem.label === nextItem.label &&
    prevItem.mediaId === nextItem.mediaId &&
    prevItem.sourceStart === nextItem.sourceStart &&
    prevItem.sourceEnd === nextItem.sourceEnd &&
    prevItem.sourceDuration === nextItem.sourceDuration &&
    prevItem.sourceFps === nextItem.sourceFps &&
    prevItem.trimStart === nextItem.trimStart &&
    prevItem.speed === nextItem.speed &&
    prevItem.isReversed === nextItem.isReversed &&
    prevItem.isGuide === nextItem.isGuide &&
    prevItem.enabled === nextItem.enabled &&
    prevItem.reverseConformStatus === nextItem.reverseConformStatus &&
    prevItem.volume === nextItem.volume &&
    prevItem.effects === nextItem.effects &&
    prevItem.audioFadeIn === nextItem.audioFadeIn &&
    prevItem.audioFadeOut === nextItem.audioFadeOut &&
    prevItem.audioFadeInCurve === nextItem.audioFadeInCurve &&
    prevItem.audioFadeOutCurve === nextItem.audioFadeOutCurve &&
    prevItem.audioFadeInCurveX === nextItem.audioFadeInCurveX &&
    prevItem.audioFadeOutCurveX === nextItem.audioFadeOutCurveX &&
    prevItem.fadeIn === nextItem.fadeIn &&
    prevItem.fadeOut === nextItem.fadeOut &&
    prevIsMask === nextIsMask &&
    prevProps.timelineDuration === nextProps.timelineDuration &&
    prevProps.trackLocked === nextProps.trackLocked &&
    prevProps.trackHidden === nextProps.trackHidden &&
    prevProps.isCompactWidth === nextProps.isCompactWidth &&
    prevProps.isDetailEligible === nextProps.isDetailEligible &&
    prevProps.onHoverChange === nextProps.onHoverChange
  )
}
