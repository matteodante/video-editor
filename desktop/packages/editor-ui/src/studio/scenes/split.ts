import { splitItemAtFrames } from '@/features/timeline/stores/actions/item-actions'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { findTimelineFrameBySourcePosition } from '@/features/timeline/utils/media-item-frames'
import { askEngine } from '@/studio/ask-engine'
import { requireClip, requireMedia } from '@/studio/sdk/context'

const METHOD = 'splitAtSceneCuts'

/** Splits a video clip at the hard cuts of its footage, as one undo step; resolves to how many cuts it plays. */
export async function splitAtSceneCuts(clipId: string): Promise<number> {
  const clip = requireClip(clipId, METHOD)
  if (clip.type !== 'video' || !clip.mediaId) throw new Error(`clip ${clipId} plays no video file`)
  const cuts = await askEngine(requireMedia(clip.mediaId, METHOD), 'scenes', (ai, absPath) => ai.sceneCuts(absPath))
  // The clip may have moved, or gone, while the engine looked.
  const current = requireClip(clipId, METHOD)
  const { fps } = useTimelineSettingsStore.getState()
  return splitItemAtFrames(
    clipId,
    cuts.map((seconds) =>
      findTimelineFrameBySourcePosition(current, seconds, fps, { clampOutOfBounds: true }),
    ),
  )
}
