import { useProjectStore } from '@/features/media-library/deps/projects'
import {
  addItems,
  removeItems,
  removeTimelineItemsExact,
  setTracks,
  useItemsStore,
  useTimelineSettingsStore,
} from '@/features/media-library/deps/timeline-stores'
import { useSelectionStore } from '@/shared/state/selection'
import {
  extractMatroskaTextSubtitleTracksFromBlob,
  type EmbeddedSubtitleTrack,
} from '@/shared/utils/matroska-subtitles'
import { getEmbeddedSubtitleSidecar, saveEmbeddedSubtitleSidecar } from '@/_legacy/infrastructure/storage'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  buildCaptionTrack,
  buildCaptionTrackAbove,
  buildSubtitleSegmentForClip,
  consolidateCaptionTextItemsToSegments,
  findCaptionTargetClipsForMedia,
  findCompatibleCaptionTrackForRanges,
} from '../utils/caption-items'

export interface ExtractEmbeddedSubtitlesResult {
  insertedItemCount: number
  cueCount: number
  trackLabel: string
}

interface EmbeddedSubtitleScanResult {
  tracks: readonly EmbeddedSubtitleTrack[]
  scannedAt: number
  fromCache: boolean
}

interface SubtitleScanProgressInfo {
  bytesRead: number
  totalBytes: number
  clusters: number
}

interface SubtitleScanOptions {
  onProgress?: (info: SubtitleScanProgressInfo) => void
  signal?: AbortSignal
}

class SubtitleSidecarService {
  async scanEmbeddedSubtitleTracks(
    media: MediaMetadata,
    file: Blob,
    options: SubtitleScanOptions = {},
  ): Promise<EmbeddedSubtitleScanResult> {
    const fingerprint = {
      fileSize: file.size,
      fileLastModified: file instanceof File ? file.lastModified : undefined,
    }
    const cached = await getEmbeddedSubtitleSidecar(media.id, fingerprint)
    if (cached) {
      options.onProgress?.({ bytesRead: file.size, totalBytes: file.size, clusters: 0 })
      return { tracks: cached.tracks, scannedAt: cached.scannedAt, fromCache: true }
    }

    const tracks = await extractMatroskaTextSubtitleTracksFromBlob(file, {
      onProgress: options.onProgress,
      signal: options.signal,
    })
    let scannedAt = Date.now()
    if (tracks.length > 0) {
      const saved = await saveEmbeddedSubtitleSidecar(media.id, fingerprint, tracks).catch(
        () => null,
      )
      if (saved) scannedAt = saved.scannedAt
    }
    return { tracks, scannedAt, fromCache: false }
  }

  insertEmbeddedSubtitleTrack(
    media: MediaMetadata,
    track: EmbeddedSubtitleTrack,
  ): ExtractEmbeddedSubtitlesResult {
    const trackLabel = formatEmbeddedSubtitleTrackLabel(track)
    const inserted = this.insertSubtitleCuesAsSegmentForMedia(media, track, trackLabel)
    return {
      insertedItemCount: inserted,
      cueCount: track.cues.length,
      trackLabel,
    }
  }

  private insertSubtitleCuesAsSegmentForMedia(
    media: MediaMetadata,
    track: EmbeddedSubtitleTrack,
    trackLabel: string,
  ): number {
    const { items, tracks } = useItemsStore.getState()
    const { fps } = useTimelineSettingsStore.getState()
    const project = useProjectStore.getState().currentProject
    const canvasWidth = project?.metadata.width ?? DEFAULT_PROJECT_WIDTH
    const canvasHeight = project?.metadata.height ?? DEFAULT_PROJECT_HEIGHT
    const clips = findCaptionTargetClipsForMedia(items, media.id)
    if (clips.length === 0) return 0

    const clipIdSet = new Set(clips.map((c) => c.id))
    const obsoleteIds = items
      .filter((item) => isSubtitleForClip(item, clipIdSet))
      .map((item) => item.id)

    const segments: import('@/types/timeline').SubtitleSegmentItem[] = []
    for (const clip of clips) {
      const segment = buildSubtitleSegmentForClip({
        trackId: clip.trackId,
        cues: track.cues,
        clip,
        timelineFps: fps,
        canvasWidth,
        canvasHeight,
        label: `${media.fileName} — ${trackLabel}`,
        source: {
          type: 'embedded-subtitles',
          mediaId: media.id,
          clipId: clip.id,
          trackNumber: track.trackNumber,
          language: track.language,
          trackName: track.name,
          codecId: track.codecId,
          importedAt: Date.now(),
        },
      })
      if (segment) segments.push(segment)
    }
    if (segments.length === 0) {
      if (obsoleteIds.length > 0) removeTimelineItemsExact(obsoleteIds)
      return 0
    }

    if (obsoleteIds.length > 0) removeTimelineItemsExact(obsoleteIds)

    const ranges = segments.map((s) => ({
      startFrame: s.from,
      endFrame: s.from + s.durationInFrames,
    }))
    let nextTracks: TimelineTrack[] = [...tracks]
    const refreshed = useItemsStore.getState()
    const captionFrontOrder = resolveCaptionFrontOrder(nextTracks, items)
    const captionTrackCandidates = Number.isFinite(captionFrontOrder)
      ? nextTracks.filter((track) => track.order < captionFrontOrder)
      : nextTracks
    let target = findCompatibleCaptionTrackForRanges(
      captionTrackCandidates,
      refreshed.items,
      ranges,
    )
    if (!target) {
      target = Number.isFinite(captionFrontOrder)
        ? buildCaptionTrackAbove(nextTracks, captionFrontOrder)
        : buildCaptionTrack(nextTracks)
      nextTracks = [...nextTracks, target].sort((a, b) => a.order - b.order)
      setTracks(nextTracks)
    }
    const placedSegments = segments.map((segment) => ({ ...segment, trackId: target.id }))

    addItems(placedSegments)
    useSelectionStore.getState().selectItems(placedSegments.map((s) => s.id))
    return placedSegments.length
  }

  consolidatePerCueCaptionsToSegments(options: { clipId?: string } = {}): {
    segmentsCreated: number
    cuesConsolidated: number
  } {
    const { items } = useItemsStore.getState()
    const { fps } = useTimelineSettingsStore.getState()
    const { segments, consumedItemIds } = consolidateCaptionTextItemsToSegments(
      items,
      fps,
      { onlyClipId: options.clipId },
    )
    if (segments.length === 0) return { segmentsCreated: 0, cuesConsolidated: 0 }

    removeItems(consumedItemIds)
    addItems(segments)
    useSelectionStore.getState().selectItems(segments.map((s) => s.id))
    return {
      segmentsCreated: segments.length,
      cuesConsolidated: segments.reduce((sum, s) => sum + s.cues.length, 0),
    }
  }
}

function isSubtitleForClip(item: TimelineItem, clipIds: ReadonlySet<string>): boolean {
  if (item.type === 'subtitle') {
    return item.source.type === 'embedded-subtitles' && clipIds.has(item.source.clipId)
  }
  if (item.type !== 'text') return false
  const source = item.captionSource
  return (
    source !== undefined &&
    (source.type === 'embedded-subtitles' || source.type === 'subtitle-import') &&
    clipIds.has(source.clipId)
  )
}

function isCaptionLayerItem(item: TimelineItem): boolean {
  return item.type === 'subtitle' || (item.type === 'text' && item.textRole === 'caption')
}

function resolveCaptionFrontOrder(
  tracks: readonly TimelineTrack[],
  items: readonly TimelineItem[],
): number {
  let frontOrder = Number.POSITIVE_INFINITY
  for (const track of tracks) {
    if (track.kind !== 'video' || track.visible === false) continue
    const trackItems = items.filter((item) => item.trackId === track.id)
    if (trackItems.length > 0 && trackItems.every(isCaptionLayerItem)) continue
    frontOrder = Math.min(frontOrder, track.order)
  }
  return frontOrder
}

export const subtitleSidecarService = new SubtitleSidecarService()

export function chooseEmbeddedSubtitleTrackForMedia(
  tracks: readonly EmbeddedSubtitleTrack[],
): EmbeddedSubtitleTrack | null {
  return chooseEmbeddedSubtitleTrack(tracks)
}

export function getEmbeddedSubtitleTrackLabel(track: EmbeddedSubtitleTrack): string {
  return formatEmbeddedSubtitleTrackLabel(track)
}

function chooseEmbeddedSubtitleTrack(
  tracks: readonly EmbeddedSubtitleTrack[],
): EmbeddedSubtitleTrack | null {
  return (
    tracks.find((track) => track.forced) ??
    tracks.find((track) => track.default) ??
    tracks.find((track) => /^en(?:g|[-_]|$)/i.test(track.language)) ??
    tracks[0] ??
    null
  )
}

function formatEmbeddedSubtitleTrackLabel(track: EmbeddedSubtitleTrack): string {
  const parts = [track.name, track.language !== 'und' ? track.language : undefined].filter(Boolean)
  return parts.length > 0 ? parts.join(' / ') : `Track ${track.trackNumber}`
}
