import type { SubtitleCue } from '@editor/host-bridge'
import type { CompositionInputProps, SubtitleExportMode } from '@/types/export'
import type { TimelineItem } from '@/types/timeline'
import { isItemEnabled } from '@/shared/utils/media-utils'
import { buildSubtitleCues } from '@/infrastructure/export/embedded-subtitle-export'

/** The subtitle modes an export offers, the same for every container. */
export const SUBTITLE_EXPORT_MODES: readonly SubtitleExportMode[] = ['off', 'burn', 'sidecar']

/** What an export does with the timeline's subtitle items (generated captions and imported files alike). */
export interface SubtitleExportPlan {
  /** Leave every subtitle item out of the picture. */
  readonly omitFromVideo: boolean
  /** The cues to write beside the video, in export seconds; `null` when no file is written. */
  readonly sidecarCues: readonly SubtitleCue[] | null
}

/** True for items governed by export subtitle mode: subtitle items and text items with `textRole: 'caption'`. */
export function isExportSubtitleItem(item: unknown): boolean {
  if (!item || typeof item !== 'object') return false
  const candidate = item as { type?: unknown; textRole?: unknown }
  return candidate.type === 'subtitle' || (candidate.type === 'text' && candidate.textRole === 'caption')
}

/**
 * The subtitle `mode` applied to `composition`: `off` burns nothing and writes nothing, `burn` (the default) burns
 * the captions in, `sidecar` writes them beside the video and burns nothing. A mode that keeps them out of the
 * picture also removes subtitle and caption-text (`textRole: 'caption'`) items from `composition`, so a render
 * from it draws none.
 */
export function prepareSubtitleExport(
  mode: SubtitleExportMode | undefined,
  composition: CompositionInputProps,
): SubtitleExportPlan {
  if (mode === undefined || mode === 'burn') return { omitFromVideo: false, sidecarCues: null }
  const cues = mode === 'sidecar' ? buildSubtitleCues(composition) : []
  composition.tracks = composition.tracks.map((track) =>
    track.items ? { ...track, items: track.items.filter((item) => !isExportSubtitleItem(item)) } : track,
  )
  return { omitFromVideo: true, sidecarCues: cues.length > 0 ? cues : null }
}

/** The items of a serialized timeline without its subtitle or caption-text (`textRole: 'caption'`) items. */
export function withoutSubtitleItems(items: readonly unknown[]): unknown[] {
  return items.filter((item) => !isExportSubtitleItem(item))
}

/**
 * Writes `cues` with the engine's SRT writer beside the video at absolute `videoPath`, never replacing an existing
 * file; returns the path written.
 */
export async function writeSubtitleSidecar(cues: readonly SubtitleCue[], videoPath: string | undefined): Promise<string> {
  const captions = typeof window !== 'undefined' ? window.editorHost?.captions : undefined
  if (!captions || videoPath === undefined) throw new Error('Writing the subtitle file needs the desktop engine')
  return captions.writeBeside(cues, videoPath)
}

function formatSrtTimestamp(seconds: number): string {
  const totalMs = Math.max(0, Math.round(seconds * 1000))
  const ms = totalMs % 1000
  const totalSec = Math.floor(totalMs / 1000)
  const sec = totalSec % 60
  const totalMin = Math.floor(totalSec / 60)
  const min = totalMin % 60
  const hours = Math.floor(totalMin / 60)
  return `${String(hours).padStart(2, '0')}:${String(min).padStart(2, '0')}:${String(sec).padStart(2, '0')},${String(ms).padStart(3, '0')}`
}

/** Formats export cues into a SubRip (`.srt`) document body for native render queue sidecar output. */
export function formatSubtitleCuesAsSrt(cues: readonly SubtitleCue[]): string {
  const blocks: string[] = []
  let index = 1
  for (const cue of cues) {
    const text = cue.text.replace(/\r\n?/g, '\n').trim()
    if (!text) continue
    const start = Math.max(0, cue.start)
    const end = Math.max(start + 0.001, cue.end)
    blocks.push(`${index}\n${formatSrtTimestamp(start)} --> ${formatSrtTimestamp(end)}\n${text}`)
    index += 1
  }
  return blocks.length > 0 ? `${blocks.join('\n\n')}\n` : ''
}

/** Derives the sidecar `.srt` path beside a video output path (e.g. `exports/movie.mp4` -> `exports/movie.srt`). */
export function sidecarSrtPathForVideo(videoPath: string): string {
  const lastSlash = Math.max(videoPath.lastIndexOf('/'), videoPath.lastIndexOf('\\'))
  const lastDot = videoPath.lastIndexOf('.')
  if (lastDot > lastSlash + 1) {
    return `${videoPath.slice(0, lastDot)}.srt`
  }
  return `${videoPath}.srt`
}

function hasTranscriptCaptionTrack(item: TimelineItem): boolean {
  if (item.type !== 'video' && item.type !== 'audio') return false
  if (item.isReversed === true) return false

  const captions = item.transcriptCaptions
  return captions?.enabled === true && captions.type === 'transcript'
}

function isLiveSubtitle(item: TimelineItem, reversedClipIds: Set<string>): boolean {
  if (item.type !== 'subtitle') return false
  if (item.source?.type !== 'transcript') return true

  return !reversedClipIds.has(item.source.clipId)
}

/** Whether the export has subtitles its subtitle mode governs: subtitle items, caption text items, or clip captions. */
export function detectTranscriptSubtitles(items: TimelineItem[]): boolean {
  const reversedClipIds = new Set(
    items
      .filter(
        (item) => (item.type === 'video' || item.type === 'audio') && item.isReversed === true,
      )
      .map((item) => item.id),
  )

  return items.some(
    (item) =>
      isItemEnabled(item) &&
      (item.type === 'subtitle'
        ? isLiveSubtitle(item, reversedClipIds)
        : (item.type === 'text' && item.textRole === 'caption') || hasTranscriptCaptionTrack(item)),
  )
}
