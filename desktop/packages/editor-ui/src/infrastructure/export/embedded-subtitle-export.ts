import type { CompositionInputProps } from '@/types/export'
import type { SubtitleCue } from '@editor/host-bridge'
import type { SubtitleSegmentItem, TextItem, TimelineItem } from '@/types/timeline'
import { isItemEnabled } from '@/shared/utils/media-utils'
import { coalesceSplitSubtitleCues, type SubtitleCueFragment } from '@/shared/utils/subtitles'

function isSubtitleItem(item: TimelineItem): item is SubtitleSegmentItem {
  return item.type === 'subtitle'
}

function isCaptionTextItem(item: TimelineItem): item is TextItem & { textRole: 'caption' } {
  return item.type === 'text' && item.textRole === 'caption'
}

/**
 * Every visible subtitle item's and caption text item's (`textRole: 'caption'`) cues
 * (generated captions and imported files alike) in export seconds, sorted.
 */
export function buildSubtitleCues(composition: CompositionInputProps): SubtitleCue[] {
  const fps = composition.fps
  const durationSeconds =
    composition.durationInFrames !== undefined ? composition.durationInFrames / fps : Infinity

  const fragments: SubtitleCueFragment[] = []

  for (const track of composition.tracks) {
    if (track.visible === false) continue

    for (const item of track.items ?? []) {
      if (!isItemEnabled(item)) continue
      const itemStartSeconds = item.from / fps
      const itemEndSeconds = (item.from + item.durationInFrames) / fps

      if (isSubtitleItem(item)) {
        const origin = item.originId?.trim()
        for (const cue of item.cues) {
          const startSeconds = Math.max(0, itemStartSeconds + cue.startSeconds)
          const endSeconds = Math.min(
            durationSeconds,
            itemEndSeconds,
            itemStartSeconds + cue.endSeconds,
          )

          if (endSeconds <= startSeconds || cue.text.trim().length === 0) continue

          const cueId = cue.id?.trim()
          fragments.push({
            start: startSeconds,
            end: endSeconds,
            text: cue.text,
            trackId: track.id,
            itemId: item.id,
            itemStart: itemStartSeconds,
            itemEnd: itemEndSeconds,
            mergeKey: origin && cueId ? `sub:${origin}:${cueId}` : null,
          })
        }
      } else if (isCaptionTextItem(item)) {
        const startSeconds = Math.max(0, itemStartSeconds)
        const endSeconds = Math.min(durationSeconds, itemEndSeconds)
        if (endSeconds <= startSeconds || item.text.trim().length === 0) continue
        const origin = item.originId?.trim()
        fragments.push({
          start: startSeconds,
          end: endSeconds,
          text: item.text,
          trackId: track.id,
          itemId: item.id,
          itemStart: itemStartSeconds,
          itemEnd: itemEndSeconds,
          mergeKey: origin ? `txt:${origin}` : null,
        })
      }
    }
  }

  return coalesceSplitSubtitleCues(fragments)
}
