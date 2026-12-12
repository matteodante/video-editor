import type { CompositionInputProps } from '@/types/export'
import type { SubtitleCue } from '@editor/host-bridge'
import type { SubtitleSegmentItem, TextItem, TimelineItem } from '@/types/timeline'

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

  const cues: SubtitleCue[] = []

  for (const track of composition.tracks) {
    if (track.visible === false) continue

    for (const item of track.items ?? []) {
      const itemStartSeconds = item.from / fps
      const itemEndSeconds = (item.from + item.durationInFrames) / fps

      if (isSubtitleItem(item)) {
        for (const cue of item.cues) {
          const startSeconds = Math.max(0, itemStartSeconds + cue.startSeconds)
          const endSeconds = Math.min(
            durationSeconds,
            itemEndSeconds,
            itemStartSeconds + cue.endSeconds,
          )

          if (endSeconds <= startSeconds || cue.text.trim().length === 0) continue

          cues.push({ start: startSeconds, end: endSeconds, text: cue.text })
        }
      } else if (isCaptionTextItem(item)) {
        const startSeconds = Math.max(0, itemStartSeconds)
        const endSeconds = Math.min(durationSeconds, itemEndSeconds)
        if (endSeconds <= startSeconds || item.text.trim().length === 0) continue
        cues.push({ start: startSeconds, end: endSeconds, text: item.text })
      }
    }
  }

  cues.sort((a, b) => a.start - b.start || a.end - b.end)

  // Cutting a clip splits any subtitle cue spanning the cut across touching pieces; merge those
  // seamless fragments back into one cue while keeping intentional repeats separated by a gap.
  const merged: SubtitleCue[] = []
  for (const cue of cues) {
    const prev = merged[merged.length - 1]
    if (prev && cue.start <= prev.end + 0.005 && prev.text.trim() === cue.text.trim()) {
      merged[merged.length - 1] = { ...prev, end: Math.max(prev.end, cue.end) }
    } else {
      merged.push(cue)
    }
  }
  return merged
}
