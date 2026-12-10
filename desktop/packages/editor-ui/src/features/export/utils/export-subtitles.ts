import type { SubtitleExportMode } from '@/types/export'
import type { TimelineItem } from '@/types/timeline'

/** The subtitle modes an export offers, the same for every container. */
export const SUBTITLE_EXPORT_MODES: readonly SubtitleExportMode[] = ['off', 'burn', 'sidecar']

/** Whether `mode` leaves the transcript captions out of the picture (no captions, or a separate file). */
export function omitsTranscriptSubtitlesFromVideo(mode: SubtitleExportMode | undefined): boolean {
  return mode === 'off' || mode === 'sidecar'
}

/** The items of a serialized timeline without the subtitle items made from transcripts. */
export function withoutTranscriptSubtitleItems(items: readonly unknown[]): unknown[] {
  return items.filter((item) => {
    const candidate = item as { type?: unknown; source?: { type?: unknown } }
    return !(candidate.type === 'subtitle' && candidate.source?.type === 'transcript')
  })
}

/** The sidecar subtitle file of the video at `videoPath`: the same name with `.srt`. */
export function sidecarPathFor(videoPath: string): string {
  return `${videoPath.replace(/\.[^./]+$/, '')}.srt`
}

function hasTranscriptCaptionTrack(item: TimelineItem): boolean {
  if (item.type !== 'video' && item.type !== 'audio') return false
  if (item.isReversed === true) return false

  const captions = item.transcriptCaptions
  return captions?.enabled === true && captions.type === 'transcript'
}

function isTranscriptFromLiveClip(item: TimelineItem, reversedClipIds: Set<string>): boolean {
  if (item.type !== 'subtitle') return false
  if (item.source.type !== 'transcript') return false

  return !reversedClipIds.has(item.source.clipId)
}

export function detectTranscriptSubtitles(items: TimelineItem[]): boolean {
  const reversedClipIds = new Set(
    items
      .filter(
        (item) => (item.type === 'video' || item.type === 'audio') && item.isReversed === true,
      )
      .map((item) => item.id),
  )

  return items.some((item) =>
    item.type === 'subtitle'
      ? isTranscriptFromLiveClip(item, reversedClipIds)
      : hasTranscriptCaptionTrack(item),
  )
}
