import type { SongBeats } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import type { ProjectMarker, TimelineItem } from '@/types/timeline'
import { resolveEngineSource } from '@/features/media-library/services/engine-source'
import { mediaLibraryService } from '@/features/media-library/services/media-library-service'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { addMarkers } from '@/features/timeline/stores/actions/marker-actions'
import { sourceSecondsToTimelineFrame } from '@/features/timeline/utils/media-item-frames'
import { requireClip, requireMedia } from '@/studio/sdk/context'
import { studioError } from '@/studio/sdk/errors'
import { transaction } from '@/studio/sdk/transaction'
import type { ClipBeats } from '@/studio/sdk/types'

const BEAT_COLOR = '#3B82F6'
const BAR_COLOR = '#F59E0B'

/** The frames a clip plays `sourceSeconds` at, in order, without the ones it does not play. */
function framesOnClip(item: TimelineItem, sourceSeconds: readonly number[], fps: number): number[] {
  const frames = sourceSeconds
    .map((seconds) => sourceSecondsToTimelineFrame(item, seconds, fps))
    .filter((frame) => frame >= item.from && frame < item.from + item.durationInFrames)
  return [...new Set(frames)].toSorted((a, b) => a - b)
}

async function songBeats(media: MediaMetadata): Promise<SongBeats | null> {
  const ai = window.editorHost?.ai
  if (!ai) throw new Error('finding beats needs the desktop engine')
  const source = await resolveEngineSource(media, 'beats', () => mediaLibraryService.getMediaFile(media))
  try {
    return await ai.songBeats(source.absPath)
  } finally {
    await source.release()
  }
}

/** Where the beats and bars of a clip's sound play on the timeline; both lists are empty when it has no beat. */
export async function findClipBeats(clipId: string, method: string): Promise<ClipBeats> {
  const item = requireClip(clipId, method, 'clipId')
  if ((item.type !== 'video' && item.type !== 'audio') || !item.mediaId) {
    throw studioError({
      code: 'UNSUPPORTED',
      method,
      message: `clip ${clipId} is a ${item.type} clip; only video and audio clips carry audio to analyse`,
      hint: 'Pass the id of a video or audio clip.',
    })
  }
  const media = requireMedia(item.mediaId, method)

  let found: SongBeats | null
  try {
    found = await songBeats(media)
  } catch (error) {
    throw studioError({
      code: 'MEDIA_UNAVAILABLE',
      method,
      message: `the audio of clip ${clipId} could not be analysed: ${error instanceof Error ? error.message : String(error)}`,
      hint: 'Check that the clip has an audio track and that its file is available.',
    })
  }

  // The clip may have moved, or gone, while the engine listened.
  const current = requireClip(clipId, method, 'clipId')
  const { fps } = useTimelineSettingsStore.getState()
  return {
    beats: framesOnClip(current, found?.beats ?? [], fps),
    bars: framesOnClip(current, found?.bars ?? [], fps),
  }
}

/** A marker for each beat on a frame that has none yet; the ones that start a bar have their own colour. */
export function newBeatMarkers({ beats, bars }: ClipBeats): ProjectMarker[] {
  const taken = new Set(useMarkersStore.getState().markers.map((marker) => marker.frame))
  const barFrames = new Set(bars)
  return beats
    .filter((frame) => !taken.has(frame))
    .map((frame) => ({
      id: crypto.randomUUID(),
      frame,
      color: barFrames.has(frame) ? BAR_COLOR : BEAT_COLOR,
    }))
}

/** Marks the beats of a clip's sound, as one undo step. */
export async function markBeats(clipId: string): Promise<ClipBeats> {
  const found = await findClipBeats(clipId, 'markers.addBeats')
  const markers = newBeatMarkers(found)
  if (markers.length > 0) transaction('MARKERS_ADD_BEATS', () => addMarkers(markers))
  return found
}
