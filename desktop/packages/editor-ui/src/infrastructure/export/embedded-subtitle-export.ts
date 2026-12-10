import type { CompositionInputProps } from '@/types/export'
import type { SubtitleCue } from '@editor/host-bridge'
import type { SubtitleSegmentItem, TimelineItem } from '@/types/timeline'

function isSubtitleItem(item: TimelineItem): item is SubtitleSegmentItem {
  return item.type === 'subtitle'
}

/** Every visible subtitle item's cues (generated captions and imported files alike) in export seconds, sorted. */
export function buildSubtitleCues(composition: CompositionInputProps): SubtitleCue[] {
  const fps = composition.fps
  const durationSeconds =
    composition.durationInFrames !== undefined ? composition.durationInFrames / fps : Infinity

  const cues: SubtitleCue[] = []

  for (const track of composition.tracks) {
    if (track.visible === false) continue

    for (const item of track.items ?? []) {
      if (!isSubtitleItem(item)) continue

      const itemStartSeconds = item.from / fps
      const itemEndSeconds = (item.from + item.durationInFrames) / fps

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
    }
  }

  cues.sort((a, b) => a.start - b.start || a.end - b.end)
  return cues
}
