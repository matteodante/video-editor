import {
  Suspense,
  lazy,
  memo,
  useCallback,
  useDeferredValue,
  useMemo,
  type ReactNode,
} from 'react'
import { Link2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { perfMarkRender } from '@/shared/logging/perf-marks'
import type { TimelineItem } from '@/types/timeline'
import { useSettingsStore } from '@/features/timeline/deps/settings'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useCompositionsStore } from '../../stores/compositions-store'
import { useSequencesStore } from '../../stores/sequences-store'
import { useItemsStore } from '../../stores/items-store'
import { useClipVisibility } from '../../hooks/use-clip-visibility'
import { useZoomStore } from '../../stores/zoom-store'
import { getDemotionAwarePixelsPerSecond } from '../../utils/timeline-dom-density'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import { getTextItemPlainText } from '@/shared/utils/text-item-spans'
import {
  getCompositionVisualSegments,
  summarizeCompositionClipContent,
  type CompositionVisualSegment,
} from '../../utils/composition-clip-summary'
import { hasLinkedAudioCompanion } from '@/shared/utils/linked-media'
import { formatSignedFrameDelta } from '@/shared/utils/time-utils'
import { useTimelineContentPixelsPerSecond } from '../../contexts/timeline-zoom-context'
import {
  WAVEFORM_MIN_WIDTH_PX,
  FILMSTRIP_MIN_WIDTH_PX,
  LazyClipFilmstrip,
  RENDER_BUFFER,
  VideoClipVisualContent,
  AudioClipVisualContent,
  ImageClipVisualContent,
  type MediaTimelineItem,
  type ClipContentProps,
} from './media-clip-visuals'

const EMPTY_COMPOSITION_LOOKUP: Record<string, never> = {}
const MEDIA_LABEL_MIN_WIDTH_PX = 28
const MEDIA_LINK_ICON_MIN_WIDTH_PX = 48
const MEDIA_LINKED_LABEL_MIN_WIDTH_PX = 56
const MEDIA_LABEL_ROW_HORIZONTAL_PADDING_PX = 16
const MEDIA_LABEL_GAP_PX = 6
const MEDIA_LINK_ICON_WIDTH_PX = 16
const MEDIA_LINKED_LABEL_VISIBLE_TEXT_WIDTH_PX = 18
const MEDIA_SYNC_OFFSET_BADGE_HORIZONTAL_PADDING_PX = 12
const MEDIA_SYNC_OFFSET_CHARACTER_WIDTH_PX = 6.25
const MEDIA_LOD_VISUAL = 1 << 0
const MEDIA_LOD_LINK_ICON = 1 << 1
const MEDIA_LOD_LABEL = 1 << 2
const MEDIA_LOD_SYNC_OFFSET = 1 << 3
const LazyCompoundClipWaveform = lazy(() =>
  import('../clip-waveform/compound-clip-waveform').then((module) => ({
    default: module.CompoundClipWaveform,
  })),
)

interface CompositionFilmstripSegmentProps {
  segment: CompositionVisualSegment
  wrapperDurationFrames: number
  wrapperClipWidthPx: number
  wrapperRenderWidthPx: number
  wrapperVisibleStartRatio: number
  wrapperVisibleEndRatio: number
  wrapperIsVisible: boolean
  fps: number
  pixelsPerSecond: number
  preferImmediateRendering: boolean
  isReversed?: boolean
}

function CompositionFilmstripSegment({
  segment,
  wrapperDurationFrames,
  wrapperClipWidthPx,
  wrapperRenderWidthPx,
  wrapperVisibleStartRatio,
  wrapperVisibleEndRatio,
  wrapperIsVisible,
  fps,
  pixelsPerSecond,
  preferImmediateRendering,
  isReversed = false,
}: CompositionFilmstripSegmentProps) {
  const mediaId = segment.mediaId
  const mediaFps = useMediaLibraryStore(
    useCallback(
      (s) => s.mediaById[mediaId]?.fps || segment.sourceFps,
      [mediaId, segment.sourceFps],
    ),
  )
  const mediaDuration = useMediaLibraryStore(
    useCallback((s) => s.mediaById[mediaId]?.duration || 0, [mediaId]),
  )

  const wrapperSpan = Math.max(1, wrapperDurationFrames)
  const widthFraction = Math.min(1, segment.durationInFrames / wrapperSpan)
  const leftFraction = Math.max(0, segment.from / wrapperSpan)
  const segmentClipWidth = Math.max(0, widthFraction * wrapperClipWidthPx)
  const segmentRenderWidth = Math.max(0, widthFraction * wrapperRenderWidthPx)

  const sourceDurationSeconds =
    mediaDuration > 0 ? mediaDuration : segment.sourceDurationFrames / Math.max(1, mediaFps)
  const sourceStartSeconds =
    mediaDuration > 0 && segment.sourceDurationFrames > 0
      ? (segment.sourceStart / segment.sourceDurationFrames) * mediaDuration
      : segment.sourceStart / Math.max(1, mediaFps)
  const sourceEndSeconds =
    sourceStartSeconds + (segment.durationInFrames / Math.max(1, fps)) * segment.speed

  const segmentEndFraction = leftFraction + widthFraction
  const overlapStart = Math.max(wrapperVisibleStartRatio, leftFraction)
  const overlapEnd = Math.min(wrapperVisibleEndRatio, segmentEndFraction)
  const hasOverlap = overlapEnd > overlapStart && widthFraction > 0
  const segmentVisibleStartRatio = hasOverlap
    ? Math.max(0, Math.min(1, (overlapStart - leftFraction) / widthFraction))
    : 0
  const segmentVisibleEndRatio = hasOverlap
    ? Math.max(0, Math.min(1, (overlapEnd - leftFraction) / widthFraction))
    : 0
  const segmentIsVisible = wrapperIsVisible && hasOverlap

  if (segmentClipWidth < FILMSTRIP_MIN_WIDTH_PX) return null

  return (
    <div
      data-filmstrip-timeline-segment
      className="absolute inset-y-0 overflow-hidden"
      style={{
        left: `${leftFraction * 100}%`,
        width: `${widthFraction * 100}%`,
      }}
    >
      <Suspense fallback={null}>
        <LazyClipFilmstrip
          mediaId={mediaId}
          clipWidth={segmentClipWidth}
          renderWidth={segmentRenderWidth}
          sourceStart={sourceStartSeconds}
          sourceEnd={sourceEndSeconds}
          sourceDuration={sourceDurationSeconds}
          trimStart={0}
          speed={segment.speed}
          isReversed={isReversed}
          fps={fps}
          isVisible={segmentIsVisible}
          visibleStartRatio={segmentVisibleStartRatio}
          visibleEndRatio={segmentVisibleEndRatio}
          pixelsPerSecond={pixelsPerSecond}
          preferImmediateRendering={preferImmediateRendering}
        />
      </Suspense>
    </div>
  )
}

interface ClipTitleTextProps {
  label: string
  badge?: ReactNode
  isLinked: boolean
  linkedSyncOffsetLabel: string | null
  showLinkIcon?: boolean
  showLabel?: boolean
  showSyncOffset?: boolean
}

function ClipTitleText({
  label,
  badge,
  isLinked,
  linkedSyncOffsetLabel,
  showLinkIcon = true,
  showLabel = true,
  showSyncOffset = true,
}: ClipTitleTextProps) {
  return (
    <div className="flex min-w-0 items-center gap-1.5 overflow-hidden">
      {linkedSyncOffsetLabel && (
        <span
          className="shrink-0 rounded bg-destructive/90 px-1.5 py-0.5 font-mono text-[10px] font-bold leading-none text-destructive-foreground"
          hidden={!showSyncOffset}
          title={`Linked clips out of sync by ${linkedSyncOffsetLabel}`}
        >
          {linkedSyncOffsetLabel}
        </span>
      )}
      {isLinked && (
        <span
          className={`inline-flex shrink-0 items-center justify-center rounded p-0.5 ${
            linkedSyncOffsetLabel
              ? 'bg-destructive/85 text-destructive-foreground'
              : 'bg-black/55 text-white/90'
          }`}
          hidden={!showLinkIcon}
          title={
            linkedSyncOffsetLabel
              ? `Linked audio/video pair out of sync by ${linkedSyncOffsetLabel}`
              : 'Linked audio/video pair'
          }
        >
          <Link2 className="h-3 w-3" />
        </span>
      )}
      {badge}
      <span className="min-w-0 truncate" hidden={!showLabel}>
        {label}
      </span>
    </div>
  )
}

function MediaClipLabel({
  label,
  isLinked,
  linkedSyncOffsetLabel,
  showLinkIcon,
  showLabel,
  showSyncOffset,
}: Omit<ClipTitleTextProps, 'badge'>) {
  return (
    <div
      className="px-2 text-[11px] font-medium truncate shrink-0"
      style={{
        height: EDITOR_LAYOUT_CSS_VALUES.timelineClipLabelRowHeight,
        lineHeight: EDITOR_LAYOUT_CSS_VALUES.timelineClipLabelRowHeight,
      }}
    >
      <ClipTitleText
        label={label}
        isLinked={isLinked}
        linkedSyncOffsetLabel={linkedSyncOffsetLabel}
        showLinkIcon={showLinkIcon}
        showLabel={showLabel}
        showSyncOffset={showSyncOffset}
      />
    </div>
  )
}

const StaticClipContent = memo(function StaticClipContent({ item }: { item: TimelineItem }) {
  perfMarkRender('ClipContent')
  const { t } = useTranslation()

  if (item.type === 'text') {
    return (
      <div className="absolute inset-0 flex flex-col justify-center px-1.5 py-0.5 overflow-hidden leading-none">
        <div className="text-[10px] text-muted-foreground truncate leading-tight">{t('timeline.staticClip.text')}</div>
        <div className="text-[11px] font-medium truncate leading-tight">
          {getTextItemPlainText(item) || t('timeline.staticClip.emptyText')}
        </div>
      </div>
    )
  }

  if (item.type === 'subtitle') {
    const cueCount = item.cues.length
    const firstCueText = item.cues[0]?.text ?? ''
    return (
      <div className="absolute inset-0 flex flex-col justify-center px-1.5 py-0.5 overflow-hidden leading-none">
        <div className="text-[10px] text-muted-foreground truncate leading-tight">
          {t('timeline.staticClip.cues', { count: cueCount })}
        </div>
        <div className="text-[11px] font-medium truncate leading-tight">
          {firstCueText || item.label || t('timeline.staticClip.subtitles')}
        </div>
      </div>
    )
  }

  if (item.type === 'adjustment') {
    const enabledEffectsCount = item.effects?.filter((effect) => effect.enabled).length ?? 0
    return (
      <div className="absolute inset-0 flex flex-col justify-center px-1.5 py-0.5 overflow-hidden leading-none">
        <div className="text-[10px] text-muted-foreground truncate leading-tight">
          {t('timeline.staticClip.adjustment')}
        </div>
        <div className="text-[11px] font-medium truncate leading-tight">
          {enabledEffectsCount > 0
            ? t('timeline.staticClip.effects', { count: enabledEffectsCount })
            : t('timeline.staticClip.noEffects')}
        </div>
      </div>
    )
  }

  return <div className="px-1.5 py-0.5 text-[11px] font-medium truncate leading-tight">{item.label}</div>
})

const DetailedCompositionClipContent = memo(function DetailedCompositionClipContent({
  item,
  clipLeftFrames,
  clipWidthFrames,
  fps,
  isLinked = false,
  preferImmediateRendering = false,
  linkedSyncOffsetFrames = null,
}: ClipContentProps) {
  perfMarkRender('ClipContent')
  const { t } = useTranslation()
  const pixelsPerSecond = useTimelineContentPixelsPerSecond(preferImmediateRendering)
  const showWaveforms = useSettingsStore((s) => s.showWaveforms)
  const showVideoFilmstrips = useSettingsStore(
    (s) => s.showFilmstrips && s.enableFilmstripExtraction,
  )

  const clipLeftPx = useMemo(
    () => (fps > 0 ? (clipLeftFrames / fps) * pixelsPerSecond : 0),
    [clipLeftFrames, fps, pixelsPerSecond],
  )
  const clipWidth = useMemo(
    () => Math.max(0, fps > 0 ? (clipWidthFrames / fps) * pixelsPerSecond : 0),
    [clipWidthFrames, fps, pixelsPerSecond],
  )
  const renderWidth = Math.ceil(clipWidth * RENDER_BUFFER)
  const clipVisibility = useClipVisibility(clipLeftPx, clipWidth, pixelsPerSecond)
  const isCompositionAudioWrapper = item.type === 'audio' && !!item.compositionId

  const compositionId =
    item.type === 'composition' || isCompositionAudioWrapper ? item.compositionId : undefined
  const composition = useCompositionsStore(
    useCallback(
      (s) => (compositionId ? (s.compositionById[compositionId] ?? null) : null),
      [compositionId],
    ),
  )
  const compositionById = useCompositionsStore(
    useCallback(
      (s) => (compositionId ? s.compositionById : EMPTY_COMPOSITION_LOOKUP),
      [compositionId],
    ),
  )
  const isSequenceClip = useSequencesStore(
    useCallback(
      (s) => (compositionId ? s.topLevelSequenceIds.includes(compositionId) : false),
      [compositionId],
    ),
  )
  const hasCompositionAudioCompanion = useItemsStore(
    useCallback(
      (s) => item.type === 'composition' && hasLinkedAudioCompanion(s.items, item),
      [item],
    ),
  )
  const compositionSummary = useMemo(() => {
    if (!composition) {
      return {
        visualMediaId: null,
        audioMediaId: null,
        hasOwnedAudio: false,
        hasMultipleOwnedAudioSources: false,
        visualSource: null,
      }
    }

    return summarizeCompositionClipContent({
      items: composition.items,
      tracks: composition.tracks,
      fps: composition.fps,
      compositionById,
    })
  }, [composition, compositionById])
  const visualSegments = useMemo<CompositionVisualSegment[]>(() => {
    if (item.type !== 'composition' || !composition) return []
    return getCompositionVisualSegments({
      wrapper: item,
      parentFps: fps,
      compositionById,
    })
  }, [item, fps, composition, compositionById])
  const showCompositionWaveform =
    showWaveforms && compositionSummary.hasOwnedAudio && !hasCompositionAudioCompanion
  const linkedSyncOffsetLabel =
    linkedSyncOffsetFrames === null ? null : formatSignedFrameDelta(linkedSyncOffsetFrames, fps)

  const renderTitleText = useCallback(
    (label: string, badge?: ReactNode) => (
      <ClipTitleText
        label={label}
        badge={badge}
        isLinked={isLinked}
        linkedSyncOffsetLabel={linkedSyncOffsetLabel}
      />
    ),
    [isLinked, linkedSyncOffsetLabel],
  )

  const compositionSourceDurationFrames = Math.max(
    1,
    composition?.durationInFrames ?? item.sourceDuration ?? item.durationInFrames,
  )
  const compositionSourceStartFrames = Math.max(0, item.sourceStart ?? item.trimStart ?? 0)
  const isReversed = item.isReversed === true
  const compoundClipTimelineFps = composition?.fps ?? fps
  const compoundClipSourceDuration = compositionSourceDurationFrames / compoundClipTimelineFps
  const compoundClipSourceStart = compositionSourceStartFrames / compoundClipTimelineFps
  const isComposite2d = composition?.editorKind === 'composite-2d'
  const compositionKindLabel = t(isComposite2d ? 'timeline.clipBadge.composition' : isSequenceClip ? 'timeline.clipBadge.sequence' : 'timeline.clipBadge.compound')
  const defaultCompositionLabel = t(isComposite2d ? 'timeline.clipBadge.composition' : 'timeline.clipBadge.compoundClip')

  const renderCompoundClipLabel = useCallback(
    (label: string) => (
      <div
        className="flex items-center gap-1.5 px-2 text-[11px] font-medium truncate shrink-0"
        style={{
          height: EDITOR_LAYOUT_CSS_VALUES.timelineClipLabelRowHeight,
          lineHeight: EDITOR_LAYOUT_CSS_VALUES.timelineClipLabelRowHeight,
        }}
      >
        {/* Badge sits after the link icon so the link icon stays flush-left like
            every other clip's label row. */}
        {renderTitleText(
          label,
          <span className="shrink-0 rounded bg-zinc-900/70 px-1.5 text-[9px] font-semibold uppercase tracking-[0.08em] text-zinc-100/90">
            {compositionKindLabel}
          </span>,
        )}
      </div>
    ),
    [compositionKindLabel, renderTitleText],
  )

  const showFilmstripContent = clipWidth >= FILMSTRIP_MIN_WIDTH_PX
  const showWaveformContent = clipWidth >= WAVEFORM_MIN_WIDTH_PX
  const showFilmstripRow = showFilmstripContent && showVideoFilmstrips
  const showWaveformRow = showWaveformContent && showCompositionWaveform && !!composition

  if (isCompositionAudioWrapper && composition) {
    return (
      <div className="absolute inset-0 flex flex-col">
        {renderCompoundClipLabel(item.label || defaultCompositionLabel)}
        {showWaveformContent && showWaveforms && (
          <div className="relative overflow-hidden bg-waveform-gradient flex-1 min-h-0">
            <Suspense fallback={null}>
              <LazyCompoundClipWaveform
                composition={composition}
                clipWidth={clipWidth}
                renderWidth={renderWidth}
                sourceStart={compoundClipSourceStart}
                sourceDuration={compoundClipSourceDuration}
                isVisible={clipVisibility.isVisible}
                visibleStartRatio={clipVisibility.visibleStartRatio}
                visibleEndRatio={clipVisibility.visibleEndRatio}
              />
            </Suspense>
          </div>
        )}
      </div>
    )
  }

  if (item.type === 'composition') {
    if (visualSegments.length > 0) {
      return (
        <div className="absolute inset-0 flex flex-col">
          {renderCompoundClipLabel(item.label || defaultCompositionLabel)}
          {showFilmstripRow && (
            <div className="relative overflow-hidden flex-1 min-h-0">
              {visualSegments.map((segment) => (
                <CompositionFilmstripSegment
                  key={segment.itemId}
                  segment={segment}
                  wrapperDurationFrames={item.durationInFrames}
                  wrapperClipWidthPx={clipWidth}
                  wrapperRenderWidthPx={renderWidth}
                  wrapperVisibleStartRatio={clipVisibility.visibleStartRatio}
                  wrapperVisibleEndRatio={clipVisibility.visibleEndRatio}
                  wrapperIsVisible={clipVisibility.isVisible}
                  fps={fps}
                  pixelsPerSecond={pixelsPerSecond}
                  preferImmediateRendering={preferImmediateRendering}
                  isReversed={isReversed}
                />
              ))}
            </div>
          )}
          {showWaveformRow && (
            <div
              className={`relative overflow-hidden bg-waveform-gradient ${
                showFilmstripRow ? '' : 'flex-1 min-h-0'
              }`}
              style={
                showFilmstripRow
                  ? { height: EDITOR_LAYOUT_CSS_VALUES.timelineWaveformRowHeight }
                  : undefined
              }
            >
              <Suspense fallback={null}>
                <LazyCompoundClipWaveform
                  composition={composition}
                  clipWidth={clipWidth}
                  renderWidth={renderWidth}
                  sourceStart={compoundClipSourceStart}
                  sourceDuration={compoundClipSourceDuration}
                  isVisible={clipVisibility.isVisible}
                  visibleStartRatio={clipVisibility.visibleStartRatio}
                  visibleEndRatio={clipVisibility.visibleEndRatio}
                />
              </Suspense>
            </div>
          )}
        </div>
      )
    }
    if (compositionSummary.hasOwnedAudio && composition && !hasCompositionAudioCompanion) {
      return (
        <div className="absolute inset-0 flex flex-col">
          {renderCompoundClipLabel(item.label || defaultCompositionLabel)}
          {showWaveformContent && showWaveforms && (
            <div className="relative overflow-hidden bg-waveform-gradient flex-1 min-h-0">
              <Suspense fallback={null}>
                <LazyCompoundClipWaveform
                  composition={composition}
                  clipWidth={clipWidth}
                  renderWidth={renderWidth}
                  sourceStart={compoundClipSourceStart}
                  sourceDuration={compoundClipSourceDuration}
                  isVisible={clipVisibility.isVisible}
                  visibleStartRatio={clipVisibility.visibleStartRatio}
                  visibleEndRatio={clipVisibility.visibleEndRatio}
                />
              </Suspense>
            </div>
          )}
        </div>
      )
    }
    return (
      <div className="absolute inset-0 flex flex-col overflow-hidden">
        {renderCompoundClipLabel(item.label || defaultCompositionLabel)}
      </div>
    )
  }

  return <div className="px-2 py-1 text-xs font-medium truncate">{item.label}</div>
})

const DetailedClipContent = memo(function DetailedClipContent(props: ClipContentProps) {
  const { item } = props

  if (item.type === 'composition' || (item.type === 'audio' && item.compositionId)) {
    return <DetailedCompositionClipContent {...props} />
  }
  return <StaticClipContent item={item} />
})

function hasBasicMediaVisuals(item: TimelineItem): boolean {
  if (item.type === 'video') {
    return !!item.mediaId
  }
  if (item.type === 'audio') {
    return !!item.mediaId && !item.compositionId
  }
  return item.type === 'image' && !!item.src && !!item.mediaId
}

function getMediaVisualMinWidthPx(item: TimelineItem): number {
  return item.type === 'audio' ? WAVEFORM_MIN_WIDTH_PX : FILMSTRIP_MIN_WIDTH_PX
}

function getSyncOffsetBadgeMinWidthPx(linkedSyncOffsetLabel: string): number {
  const badgeWidthPx =
    MEDIA_SYNC_OFFSET_BADGE_HORIZONTAL_PADDING_PX +
    linkedSyncOffsetLabel.length * MEDIA_SYNC_OFFSET_CHARACTER_WIDTH_PX
  return MEDIA_LABEL_ROW_HORIZONTAL_PADDING_PX + Math.ceil(badgeWidthPx)
}

const WidthGatedMediaClipContent = memo(function WidthGatedMediaClipContent(
  props: ClipContentProps,
) {
  const {
    item,
    clipWidthFrames,
    fps,
    isLinked = false,
    linkedSyncOffsetFrames = null,
    isDetailEligible = true,
  } = props
  const minVisualWidthPx = getMediaVisualMinWidthPx(item)
  const linkedSyncOffsetLabel =
    linkedSyncOffsetFrames === null ? null : formatSignedFrameDelta(linkedSyncOffsetFrames, fps)
  const syncOffsetBadgeMinWidthPx =
    linkedSyncOffsetLabel === null ? null : getSyncOffsetBadgeMinWidthPx(linkedSyncOffsetLabel)
  const mediaLod = useZoomStore(
    useCallback(
      (state) => {
        if (fps <= 0 || !isDetailEligible) return 0
        const durationSeconds = clipWidthFrames / fps
        const detailPixelsPerSecond = getDemotionAwarePixelsPerSecond(
          state.contentPixelsPerSecond,
          state.pixelsPerSecond,
          state.isZoomInteracting,
        )
        const detailWidthPx = durationSeconds * detailPixelsPerSecond
        let lod = 0
        if (detailWidthPx >= minVisualWidthPx) lod |= MEDIA_LOD_VISUAL
        if (syncOffsetBadgeMinWidthPx !== null) {
          if (detailWidthPx >= syncOffsetBadgeMinWidthPx) {
            lod |= MEDIA_LOD_SYNC_OFFSET
          }
          const syncOffsetLinkIconMinWidthPx =
            syncOffsetBadgeMinWidthPx + MEDIA_LABEL_GAP_PX + MEDIA_LINK_ICON_WIDTH_PX
          if (detailWidthPx >= syncOffsetLinkIconMinWidthPx) {
            lod |= MEDIA_LOD_LINK_ICON
          }
          const syncOffsetLabelMinWidthPx =
            syncOffsetLinkIconMinWidthPx +
            MEDIA_LABEL_GAP_PX +
            MEDIA_LINKED_LABEL_VISIBLE_TEXT_WIDTH_PX
          if (detailWidthPx >= syncOffsetLabelMinWidthPx) {
            lod |= MEDIA_LOD_LABEL
          }
        } else {
          if (detailWidthPx >= MEDIA_LINK_ICON_MIN_WIDTH_PX) lod |= MEDIA_LOD_LINK_ICON
          const labelThreshold = isLinked
            ? MEDIA_LINKED_LABEL_MIN_WIDTH_PX
            : MEDIA_LABEL_MIN_WIDTH_PX
          if (detailWidthPx >= labelThreshold) lod |= MEDIA_LOD_LABEL
        }
        return lod
      },
      [
        clipWidthFrames,
        fps,
        isDetailEligible,
        isLinked,
        minVisualWidthPx,
        syncOffsetBadgeMinWidthPx,
      ],
    ),
  )
  const deferredMediaLod = useDeferredValue(mediaLod)
  const visibleMediaLod = mediaLod & deferredMediaLod
  const showVisualDetail = (visibleMediaLod & MEDIA_LOD_VISUAL) !== 0
  const showLinkIcon = (visibleMediaLod & MEDIA_LOD_LINK_ICON) !== 0
  const showLabel = (visibleMediaLod & MEDIA_LOD_LABEL) !== 0
  const showSyncOffset = (visibleMediaLod & MEDIA_LOD_SYNC_OFFSET) !== 0
  const hasVisibleClipContent = showVisualDetail || showLinkIcon || showLabel || showSyncOffset

  perfMarkRender('ClipContent')

  return (
    <div
      className="absolute inset-0 flex flex-col"
      data-media-clip-content
      hidden={!hasVisibleClipContent}
      style={!hasVisibleClipContent ? { display: 'none' } : undefined}
    >
      <MediaClipLabel
        label={item.label}
        isLinked={isLinked}
        linkedSyncOffsetLabel={linkedSyncOffsetLabel}
        showLinkIcon={showLinkIcon}
        showLabel={showLabel}
        showSyncOffset={showSyncOffset}
      />
      {showVisualDetail && item.type === 'video' && (
        <VideoClipVisualContent {...props} item={item as MediaTimelineItem & { type: 'video' }} />
      )}
      {showVisualDetail && item.type === 'audio' && (
        <AudioClipVisualContent {...props} item={item as MediaTimelineItem & { type: 'audio' }} />
      )}
      {showVisualDetail && item.type === 'image' && (
        <ImageClipVisualContent {...props} item={item as MediaTimelineItem & { type: 'image' }} />
      )}
    </div>
  )
})

export const ClipContent = memo(function ClipContent(props: ClipContentProps) {
  if (props.isCompactWidth === true) {
    return null
  }
  if (hasBasicMediaVisuals(props.item)) {
    return <WidthGatedMediaClipContent {...props} />
  }
  if (props.isDetailEligible === false) {
    return null
  }
  return <DetailedClipContent {...props} />
})
