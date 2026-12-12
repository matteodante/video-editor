import type { SubtitleCue, SubtitleFileFormat } from '@editor/host-bridge'
import type {
  SubtitleSegmentItem,
  SubtitleSegmentSource,
  TimelineItem,
  TimelineTrack,
} from '@/types/timeline'
import { coalesceSplitSubtitleCues, type SubtitleCueFragment } from '@/shared/utils/subtitles'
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
  const fragments: SubtitleCueFragment[] = []
  const push = (
    start: number,
    end: number,
    text: string,
    item: TimelineItem,
    itemStart: number,
    itemEnd: number,
    mergeKey: string | null,
  ) => {
    if (end > start && text.trim().length > 0) {
      fragments.push({
        start,
        end,
        text,
        trackId: item.trackId,
        itemId: item.id,
        itemStart,
        itemEnd,
        mergeKey,
      })
    }
  }

  for (const item of items) {
    if (hidden.has(item.trackId)) continue
    const itemStart = item.from / fps
    const itemEnd = (item.from + item.durationInFrames) / fps
    if (item.type === 'text' && item.textRole === 'caption') {
      const origin = item.originId?.trim()
      push(itemStart, itemEnd, item.text, item, itemStart, itemEnd, origin ? `txt:${origin}` : null)
    } else if (item.type === 'subtitle') {
      const origin = item.originId?.trim()
      for (const cue of item.cues) {
        const cueId = cue.id?.trim()
        push(
          itemStart + Math.max(0, cue.startSeconds),
          Math.min(itemEnd, itemStart + cue.endSeconds),
          cue.text,
          item,
          itemStart,
          itemEnd,
          origin && cueId ? `sub:${origin}:${cueId}` : null,
        )
      }
    }
  }

  return coalesceSplitSubtitleCues(fragments)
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
