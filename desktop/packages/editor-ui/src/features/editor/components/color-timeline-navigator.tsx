import { memo, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from 'react'
import { useShallow } from 'zustand/react/shallow'
import { useTranslation } from 'react-i18next'
import { Film, ListVideo } from 'lucide-react'
import {
  useItemsStore,
  useMarkersStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import type { GpuEffectInstance } from '@/infrastructure/gpu-effects'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { renderGradedTileFrame } from '@/features/editor/utils/color-grade-tile-renderer'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { useGizmoStore } from '@/features/editor/deps/preview'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { cn } from '@/shared/ui/cn'
import {
  buildTimelineAnnotationModel,
  type TimelineAnnotationMarker,
} from '@/shared/timeline/timeline-annotations'
import {
  resolveColorGradeThumbnailTreatment,
  type ColorGradeThumbnailTreatment,
} from '@/features/editor/utils/color-grade-thumbnail-treatment'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import {
  MiniTimelineAnnotations,
  MiniTimelineIoLane,
  MiniTimelinePlayhead,
  MiniTimelineRuler,
  MiniTimelineTrackLanes,
  resolveMiniTimelineMaxFrame,
  useClipStartFrameUrl,
  useMediaPosterUrls,
  useMiniTimelineScrub,
  MINI_TIMELINE_LABEL_WIDTH,
  MINI_TIMELINE_RULER_HEIGHT,
  type MiniFilmTileClip,
  type MiniTimelineClip,
} from './mini-timeline'

const TEST_ID_PREFIX = 'color-timeline'
const FILMSTRIP_HEIGHT = 54
const ROW_HEIGHT = 22
const VISIBLE_ROWS = 4
const COMPACT_IO_LANE_HEIGHT = 8
const HEADER_HEIGHT = COMPACT_IO_LANE_HEIGHT + MINI_TIMELINE_RULER_HEIGHT
const VIDEO_TRACK_NAME_REGEX = /^V\d+$/i

type ColorNavigatorMode = 'timeline' | 'filmstrip'

interface ColorTimelineClip extends MiniFilmTileClip {
  trackId: string
  effects: readonly ItemEffect[]
  gradeThumbnail: ColorGradeThumbnailTreatment
}

function isVisualNavigatorItem(item: TimelineItem): boolean {
  return item.type !== 'audio' && item.type !== 'subtitle'
}

function isNavigatorVideoTrack(track: TimelineTrack): boolean {
  if (track.isGroup) return false
  if (track.kind === 'audio') return false
  if (track.kind === 'video') return true
  return VIDEO_TRACK_NAME_REGEX.test(track.name)
}

function getNavigatorLabel(item: TimelineItem): string {
  const label = item.label.trim()
  if (label) return label
  return item.type === 'adjustment' ? 'Grade' : item.type
}

function getThumbnailUrl(item: TimelineItem): string | undefined {
  return 'thumbnailUrl' in item ? item.thumbnailUrl : undefined
}

const GRADE_TILE_MAX_DIMENSION = 256
const GRADE_RENDER_DEBOUNCE_MS = 100

function toGpuEffectInstances(effects: readonly ItemEffect[]): GpuEffectInstance[] {
  return effects
    .filter((entry) => entry.enabled && entry.effect.type === 'gpu-effect')
    .map((entry) => {
      const gpu = entry.effect as GpuEffect
      return {
        id: entry.id,
        type: gpu.gpuEffectType,
        name: gpu.gpuEffectType,
        enabled: true,
        params: { ...gpu.params },
      }
    })
}

function useGradedTileThumbnail(
  baseUrl: string | undefined,
  instances: GpuEffectInstance[],
): string | undefined {
  const signature = useMemo(() => JSON.stringify(instances), [instances])
  const [gradedUrl, setGradedUrl] = useState<string | undefined>(undefined)

  const instancesRef = useRef(instances)
  instancesRef.current = instances

  useEffect(() => {
    const current = instancesRef.current
    setGradedUrl(undefined)
    if (!baseUrl || current.length === 0) {
      return
    }
    let cancelled = false
    const timer = setTimeout(() => {
      void renderGradedTileFrame(baseUrl, current, GRADE_TILE_MAX_DIMENSION).then((blob) => {
        if (cancelled || !blob) return
        setGradedUrl(URL.createObjectURL(blob))
      })
    }, GRADE_RENDER_DEBOUNCE_MS)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [baseUrl, signature])

  useEffect(() => {
    return () => {
      if (gradedUrl) URL.revokeObjectURL(gradedUrl)
    }
  }, [gradedUrl])

  return instances.length > 0 ? gradedUrl : undefined
}

interface ColorFilmTileProps {
  clip: ColorTimelineClip
  index: number
  selected: boolean
  fps: number
  posterUrl?: string
  onSelect: (clip: ColorTimelineClip, event?: MouseEvent<HTMLButtonElement>) => void
}

function resolveColorTileBaseUrl(
  startFrameUrl: string | null | undefined,
  clip: ColorTimelineClip,
  posterUrl: string | undefined,
): string | undefined {
  return startFrameUrl ?? posterUrl ?? clip.thumbnailUrl
}

function resolveColorTileVisuals(
  clip: ColorTimelineClip,
  baseUrl: string | undefined,
  gradedUrl: string | undefined,
) {
  const hasGrade = clip.gradeThumbnail.hasGrade
  const showCssGradeFallback = !gradedUrl && hasGrade
  return {
    thumbnailUrl: gradedUrl ?? baseUrl,
    showCssGradeFallback,
    imageGradeStyle: showCssGradeFallback ? clip.gradeThumbnail.imageStyle : undefined,
    imageDataAttributes: {
      'data-graded-thumbnail': hasGrade ? 'true' : undefined,
      'data-grade-source': gradedUrl ? 'gpu' : hasGrade ? 'css' : undefined,
    },
  }
}

const ColorFilmTile = memo(function ColorFilmTile({
  clip,
  index,
  selected,
  fps,
  posterUrl,
  onSelect,
}: ColorFilmTileProps) {
  const startFrameUrl = useClipStartFrameUrl(clip, fps)
  const baseUrl = resolveColorTileBaseUrl(startFrameUrl, clip, posterUrl)

  const gradeInstances = useMemo(() => toGpuEffectInstances(clip.effects), [clip.effects])
  const gradedUrl = useGradedTileThumbnail(baseUrl, gradeInstances)

  const { thumbnailUrl, showCssGradeFallback, imageGradeStyle, imageDataAttributes } =
    resolveColorTileVisuals(clip, baseUrl, gradedUrl)

  const timecodeText = formatTimecodeCompact(clip.from, fps)

  return (
    <button
      type="button"
      onClick={(event) => onSelect(clip, event)}
      data-testid={`${TEST_ID_PREFIX}-film-tile`}
      data-clip-id={clip.id}
      aria-pressed={selected}
      title={`${clip.label} · ${clip.trackName} · ${timecodeText}`}
      data-tooltip={`${clip.label} (${timecodeText})`}
      className={cn(
        'relative flex h-[44px] w-[78px] shrink-0 overflow-hidden rounded-[2px] border bg-black/70 text-left transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring',
        selected ? 'border-primary ring-1 ring-primary/80' : 'border-border/70 hover:border-border',
      )}
    >
      {thumbnailUrl ? (
        <img
          src={thumbnailUrl}
          alt={clip.label}
          className="h-full w-full object-cover"
          style={imageGradeStyle}
          {...imageDataAttributes}
        />
      ) : (
        <span className="m-auto px-1 text-[9px] font-medium text-zinc-400 truncate">
          {clip.label}
        </span>
      )}
      {showCssGradeFallback && clip.gradeThumbnail.overlayStyle ? (
        <span
          className="pointer-events-none absolute inset-0"
          data-testid={`${TEST_ID_PREFIX}-grade-overlay`}
          style={clip.gradeThumbnail.overlayStyle}
        />
      ) : null}
      <span className="pointer-events-none absolute left-0.5 top-0.5 rounded bg-black/70 px-1 font-mono text-[8px] leading-tight text-zinc-200">
        {index + 1}
      </span>
      {clip.gradeThumbnail.hasGrade ? (
        <span
          className="pointer-events-none absolute right-0.5 top-0.5 flex h-1 w-4 overflow-hidden rounded-full border border-black/45 shadow-sm"
          aria-hidden="true"
        >
          <span className="h-full flex-1 bg-red-500" />
          <span className="h-full flex-1 bg-lime-400" />
          <span className="h-full flex-1 bg-sky-500" />
        </span>
      ) : null}
      <span className="pointer-events-none absolute inset-x-0 bottom-0 truncate bg-gradient-to-t from-black/85 to-transparent px-1 py-0.5 text-[8px] leading-tight text-zinc-100">
        {clip.label}
      </span>
    </button>
  )
})

export const ColorTimelineNavigator = memo(function ColorTimelineNavigator() {
  const { t } = useTranslation()
  const [mode, setMode] = useState<ColorNavigatorMode>('timeline')
  const { items, tracks } = useItemsStore(useShallow((s) => ({ items: s.items, tracks: s.tracks })))
  const { markers, inPoint, outPoint } = useMarkersStore(
    useShallow((s) => ({ markers: s.markers, inPoint: s.inPoint, outPoint: s.outPoint })),
  )
  const setCurrentFrame = usePlaybackStore((s) => s.setCurrentFrame)
  const setPreviewFrame = usePlaybackStore((s) => s.setPreviewFrame)
  const pausePlayback = usePlaybackStore((s) => s.pause)
  const fps = useTimelineSettingsStore((s) => s.fps)
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const selectedMarkerId = useSelectionStore((s) => s.selectedMarkerId)
  const selectItems = useSelectionStore((s) => s.selectItems)
  const selectMarker = useSelectionStore((s) => s.selectMarker)
  const livePreviewEdits = useGizmoStore((s) => s.preview)
  const suppressPlayheadPreviewRef = useRef(false)

  const selectedItemIdSet = useMemo(() => new Set(selectedItemIds), [selectedItemIds])
  const videoTrackRows = useMemo(
    () => tracks.filter(isNavigatorVideoTrack).sort((a, b) => a.order - b.order),
    [tracks],
  )
  const rowCount = Math.max(1, videoTrackRows.length)
  const visibleHeight = Math.min(rowCount, VISIBLE_ROWS) * ROW_HEIGHT
  const scrollRef = useRef<HTMLDivElement>(null)
  const selectedTrack = items.find((item) => item.id === selectedItemIds[0])?.trackId
  const selectedRow = videoTrackRows.findIndex((track) => track.id === selectedTrack)
  useEffect(() => {
    const scroller = scrollRef.current
    if (!scroller || selectedRow < 0) return
    const top = selectedRow * ROW_HEIGHT
    if (top < scroller.scrollTop) scroller.scrollTop = top
    else if (top + ROW_HEIGHT > scroller.scrollTop + visibleHeight) {
      scroller.scrollTop = top + ROW_HEIGHT - visibleHeight
    }
  }, [selectedRow, visibleHeight, mode])
  const trackNameById = useMemo(
    () => new Map(tracks.map((track) => [track.id, track.name || track.id])),
    [tracks],
  )
  const filmClips = useMemo<ColorTimelineClip[]>(
    () =>
      items
        .filter(isVisualNavigatorItem)
        .map((item) => ({
          id: item.id,
          type: item.type,
          label: getNavigatorLabel(item),
          trackName: trackNameById.get(item.trackId) ?? 'V1',
          mediaId: item.mediaId,
          from: item.from,
          durationInFrames: item.durationInFrames,
          sourceStart: item.sourceStart,
          sourceEnd: item.sourceEnd,
          sourceDuration: item.sourceDuration,
          sourceFps: item.sourceFps,
          sourceFrameOffset: item.sourceFrameOffset,
          speed: item.speed,
          speedCurve: item.speedCurve,
          isReversed: item.isReversed,
          trimStartFrames: item.trimStart ?? 0,
          thumbnailUrl: getThumbnailUrl(item),
          trackId: item.trackId,
          effects: livePreviewEdits?.[item.id]?.effects ?? item.effects ?? [],
          gradeThumbnail: resolveColorGradeThumbnailTreatment(
            livePreviewEdits?.[item.id]?.effects ?? item.effects,
          ),
        }))
        .sort((a, b) => a.from - b.from || a.trackId.localeCompare(b.trackId)),
    [items, livePreviewEdits, trackNameById],
  )
  const miniClips = useMemo<MiniTimelineClip[]>(
    () =>
      filmClips.map((clip) => ({
        id: clip.id,
        trackId: clip.trackId,
        from: clip.from,
        durationInFrames: clip.durationInFrames,
        label: clip.label,
      })),
    [filmClips],
  )
  const posterMediaIds = useMemo(
    () =>
      Array.from(
        new Set(filmClips.map((clip) => clip.mediaId).filter((id): id is string => Boolean(id))),
      ),
    [filmClips],
  )
  const posterUrls = useMediaPosterUrls(posterMediaIds)
  const timelineMaxFrame = resolveMiniTimelineMaxFrame({ items, markers, inPoint, outPoint })
  const annotationModel = useMemo(
    () => buildTimelineAnnotationModel({ markers, inPoint, outPoint, maxFrame: timelineMaxFrame }),
    [inPoint, markers, outPoint, timelineMaxFrame],
  )

  const scrubHandlers = useMiniTimelineScrub({
    maxFrame: timelineMaxFrame,
    fps,
    labelWidth: MINI_TIMELINE_LABEL_WIDTH,
  })

  const seekToClip = useCallback(
    (clip: { id: string; from: number }, event?: MouseEvent<HTMLButtonElement>) => {
      if (event && (event.shiftKey || event.metaKey || event.ctrlKey)) {
        const current = useSelectionStore.getState().selectedItemIds
        const next = current.includes(clip.id)
          ? current.filter((id) => id !== clip.id)
          : [...current, clip.id]
        selectItems(next)
        return
      }
      pausePlayback()
      setPreviewFrame(null)
      setCurrentFrame(clip.from)
      selectItems([clip.id])
    },
    [pausePlayback, selectItems, setCurrentFrame, setPreviewFrame],
  )

  const seekToMarker = useCallback(
    (marker: TimelineAnnotationMarker) => {
      pausePlayback()
      setPreviewFrame(null)
      setCurrentFrame(marker.frame)
      selectMarker(marker.id)
    },
    [pausePlayback, selectMarker, setCurrentFrame, setPreviewFrame],
  )

  return (
    <section
      className="panel-bg shrink-0 overflow-hidden border-y border-border bg-[#24252b]"
      aria-label={t('editor.colorTimeline.label')}
      data-testid="color-timeline-navigator"
      style={{ height: mode === 'filmstrip' ? FILMSTRIP_HEIGHT : HEADER_HEIGHT + visibleHeight + 2 }}
    >
      <div className="flex h-full min-w-0">
        <div
          className="flex w-7 shrink-0 flex-col items-center justify-center gap-0.5 border-r border-black/40 bg-[#1f2026] px-0.5"
          role="group"
          aria-label={t('editor.colorTimeline.label')}
        >
          <button
            type="button"
            data-testid="color-timeline-mode-timeline"
            aria-pressed={mode === 'timeline'}
            onClick={() => setMode('timeline')}
            title={t('timeline.header.title')}
            data-tooltip={t('timeline.header.title')}
            aria-label={t('timeline.header.title')}
            className={cn(
              'flex h-[22px] w-[22px] items-center justify-center rounded-sm transition-colors',
              mode === 'timeline'
                ? 'bg-primary text-primary-foreground'
                : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
            )}
          >
            <ListVideo className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            data-testid="color-timeline-mode-filmstrip"
            aria-pressed={mode === 'filmstrip'}
            onClick={() => setMode('filmstrip')}
            title={t('media.library.preparationType.filmstrip')}
            data-tooltip={t('media.library.preparationType.filmstrip')}
            aria-label={t('media.library.preparationType.filmstrip')}
            className={cn(
              'flex h-[22px] w-[22px] items-center justify-center rounded-sm transition-colors',
              mode === 'filmstrip'
                ? 'bg-primary text-primary-foreground'
                : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
            )}
          >
            <Film className="h-3.5 w-3.5" />
          </button>
        </div>

        {mode === 'filmstrip' ? (
          <div
            className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto overflow-y-hidden px-1.5"
            data-testid="color-timeline-filmstrip-scroll"
          >
            {filmClips.length > 0 ? (
              filmClips.map((clip, index) => (
                <ColorFilmTile
                  key={`${clip.id}-film-tile`}
                  clip={clip}
                  index={index}
                  selected={selectedItemIdSet.has(clip.id)}
                  fps={fps}
                  posterUrl={clip.mediaId ? posterUrls.get(clip.mediaId) : undefined}
                  onSelect={seekToClip}
                />
              ))
            ) : (
              <div className="flex h-full items-center px-2 text-[10px] font-medium text-zinc-500">
                {t('editor.colorTimeline.noClip')}
              </div>
            )}
          </div>
        ) : (
          <div
            ref={scrollRef}
            data-testid="color-timeline-scroll"
            className="min-w-0 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain bg-[#1d1e23]"
          >
            <div
              className="relative cursor-ew-resize"
              data-testid="color-timeline-scrub-surface"
              {...scrubHandlers}
            >
              <div className="sticky top-0 z-10 bg-[#202127]">
                <div className="relative border-b border-black/40" style={{ height: COMPACT_IO_LANE_HEIGHT }}>
                  <MiniTimelineIoLane
                    model={annotationModel}
                    timelineMaxFrame={timelineMaxFrame}
                    labelWidth={MINI_TIMELINE_LABEL_WIDTH}
                    suppressPlayheadPreviewRef={suppressPlayheadPreviewRef}
                    testIdPrefix={TEST_ID_PREFIX}
                  />
                </div>
                <MiniTimelineRuler
                  labelWidth={MINI_TIMELINE_LABEL_WIDTH}
                  maxFrame={timelineMaxFrame}
                  fps={fps}
                />
                <div
                  className="pointer-events-none absolute inset-x-0"
                  style={{ top: COMPACT_IO_LANE_HEIGHT, height: MINI_TIMELINE_RULER_HEIGHT + visibleHeight }}
                >
                  <MiniTimelineAnnotations
                    model={annotationModel}
                    selectedMarkerId={selectedMarkerId}
                    onMarkerPress={seekToMarker}
                    labelWidth={MINI_TIMELINE_LABEL_WIDTH}
                    testIdPrefix={TEST_ID_PREFIX}
                  />
                  <MiniTimelinePlayhead
                    labelWidth={MINI_TIMELINE_LABEL_WIDTH}
                    maxFrame={timelineMaxFrame}
                    handle="flag"
                    pointer
                    suppressPreviewRef={suppressPlayheadPreviewRef}
                    testId="color-timeline-playhead"
                  />
                </div>
              </div>
              <MiniTimelineTrackLanes
                tracks={videoTrackRows}
                clips={miniClips}
                selectedIds={selectedItemIdSet}
                maxFrame={timelineMaxFrame}
                trackAreaHeight={rowCount * ROW_HEIGHT}
                labelWidth={MINI_TIMELINE_LABEL_WIDTH}
                onSelectClip={seekToClip}
                fallbackLabelPrefix="V"
                clipTestId="color-timeline-mini-clip"
              />
            </div>
          </div>
        )}
      </div>
    </section>
  )
})
