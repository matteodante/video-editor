import type { SubtitleCue, SubtitleFileFormat } from '@editor/host-bridge'
import type {
  SubtitleSegmentItem,
  SubtitleSegmentSource,
  TimelineItem,
  TimelineTrack,
} from '@/types/timeline'
import {
  buildCaptionTrackAbove,
  buildSubtitleSegment,
  type CaptionTextItemTemplate,
} from '../deps/media-library'

export interface CaptionFile {
  readonly path: string
  readonly format: SubtitleFileFormat
  readonly cues: readonly SubtitleCue[]
}

/** The caption text items and subtitle items as cues in timeline seconds, sorted by start; hidden tracks left out. */
export function captionItemCues(
  items: readonly TimelineItem[],
  tracks: readonly TimelineTrack[],
  fps: number,
): SubtitleCue[] {
  const hidden = new Set(tracks.filter((track) => track.visible === false).map((track) => track.id))
  const cues: SubtitleCue[] = []
  const push = (start: number, end: number, text: string) => {
    if (end > start && text.trim().length > 0) cues.push({ start, end, text })
  }

  for (const item of items) {
    if (hidden.has(item.trackId)) continue
    const itemStart = item.from / fps
    const itemEnd = (item.from + item.durationInFrames) / fps
    if (item.type === 'text' && item.textRole === 'caption') {
      push(itemStart, itemEnd, item.text)
    } else if (item.type === 'subtitle') {
      for (const cue of item.cues) {
        push(
          itemStart + Math.max(0, cue.startSeconds),
          Math.min(itemEnd, itemStart + cue.endSeconds),
          cue.text,
        )
      }
    }
  }

  cues.sort((a, b) => a.start - b.start || a.end - b.end)

  // Cutting a clip splits any subtitle cue spanning the cut across touching pieces; merge those
  // seamless fragments back into one cue while keeping intentional repeats separated by a gap.
  const merged: SubtitleCue[] = []
  for (const cue of cues) {
    const prev = merged[merged.length - 1]
    if (
      prev &&
      cue.start <= prev.end + 0.005 &&
      prev.text.trim() === cue.text.trim()
    ) {
      merged[merged.length - 1] = { ...prev, end: Math.max(prev.end, cue.end) }
    } else {
      merged.push(cue)
    }
  }
  return merged
}

function fileName(path: string): string {
  return path.split(/[\\/]/).pop() || path
}

/** A new caption track above every track, and one subtitle item holding the file's cues at their timeline times. */
export function buildImportedCaptions({
  file,
  tracks,
  fps,
  canvasWidth,
  canvasHeight,
  styleTemplate,
}: {
  file: CaptionFile
  tracks: readonly TimelineTrack[]
  fps: number
  canvasWidth: number
  canvasHeight: number
  styleTemplate?: CaptionTextItemTemplate
}): { track: TimelineTrack; item: SubtitleSegmentItem } | null {
  const topOrder = tracks.reduce((min, track) => Math.min(min, track.order), 0)
  const track = buildCaptionTrackAbove(tracks, topOrder)
  const name = fileName(file.path)
  const source: SubtitleSegmentSource = {
    type: 'subtitle-import',
    fileName: name,
    format: file.format,
    importedAt: Date.now(),
  }
  const item = buildSubtitleSegment({
    trackId: track.id,
    cues: file.cues.map((cue, index) => ({
      id: `cue-${index + 1}`,
      startSeconds: cue.start,
      endSeconds: cue.end,
      text: cue.text,
    })),
    timelineFps: fps,
    canvasWidth,
    canvasHeight,
    source,
    label: name,
    ...(styleTemplate ? { styleTemplate } : {}),
  })
  return item ? { track, item } : null
}
