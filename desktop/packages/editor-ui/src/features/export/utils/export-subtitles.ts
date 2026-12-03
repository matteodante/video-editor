import type { SubtitleExportMode } from '@/types/export'
import type { TimelineItem } from '@/types/timeline'
import type { ClientVideoContainer } from '../deps/renderer'

export function getSubtitleModeOptions(container: ClientVideoContainer): SubtitleExportMode[] {
  return container === 'webm' || container === 'mkv'
    ? ['off', 'burn', 'embedded', 'sidecar']
    : ['off', 'burn', 'sidecar']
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
