import type { TimelineItem } from '@/types/timeline'
import { splitItemAtFrames } from '@/features/timeline/stores/actions/item-actions'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { getMediaSourceFps } from '@/features/timeline/utils/media-item-frames'
import { askEngine } from '@/studio/ask-engine'
import { requireClip, requireMedia } from '@/studio/sdk/context'
import { clipSourcePosition } from '@/studio/speed'
import { rateValue, toRate } from '@/studio/time'

const METHOD = 'splitAtSceneCuts'

/** The first timeline frame a clip shows the other side of a cut at; its start or its end when it plays one side only. */
function cutFrame(clip: TimelineItem, cutSeconds: number, fps: number): number {
  const sourceFps = getMediaSourceFps(clip, fps)
  const timing = { ...clip, sourceFps }
  const cut = Math.round(cutSeconds * rateValue(toRate(sourceFps)))
  const isPast = (frame: number) => {
    const shown = clipSourcePosition(timing, frame, fps).frame
    return clip.type === 'video' && clip.isReversed ? shown < cut : shown >= cut
  }
  let first = 0
  let end = clip.durationInFrames
  while (first < end) {
    const middle = Math.floor((first + end) / 2)
    if (isPast(middle)) end = middle
    else first = middle + 1
  }
  return clip.from + first
}

/** Splits a video clip at the hard cuts of its footage, as one undo step; resolves to how many cuts it plays. */
export async function splitAtSceneCuts(clipId: string): Promise<number> {
  const clip = requireClip(clipId, METHOD)
  if (clip.type !== 'video' || !clip.mediaId) throw new Error(`clip ${clipId} plays no video file`)
  const cuts = await askEngine(requireMedia(clip.mediaId, METHOD), 'scenes', (ai, absPath) => ai.sceneCuts(absPath))
  // The clip may have moved, or gone, while the engine looked.
  const current = requireClip(clipId, METHOD)
  const { fps } = useTimelineSettingsStore.getState()
  return splitItemAtFrames(clipId, cuts.map((seconds) => cutFrame(current, seconds, fps)))
}
