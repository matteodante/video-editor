import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { addMarker } from '@/features/timeline/stores/actions/marker-actions'
import {
  getItemSourceSpanSeconds,
  sourceSecondsToTimelineFrame,
} from '@/features/timeline/utils/media-item-frames'
import { requireClip } from '@/studio/sdk/context'
import { studioError } from '@/studio/sdk/errors'
import { transaction } from '@/studio/sdk/transaction'
import { analyzeMediaBeats } from './analyze'
import { normalizeBeatStrength } from './detect'

export interface MarkBeatsOptions {
  strength?: number
}

export function beatFramesOnClip(
  item: TimelineItem,
  sourceSeconds: readonly number[],
  timelineFps: number,
): number[] {
  const first = item.from
  const last = item.from + item.durationInFrames - 1
  const frames = new Set<number>()
  for (const seconds of sourceSeconds) {
    const frame = sourceSecondsToTimelineFrame(item, seconds, timelineFps)
    if (frame >= first && frame <= last) frames.add(frame)
  }
  return [...frames].toSorted((a, b) => a - b)
}

export async function findBeatFrames(
  clipId: string,
  options: MarkBeatsOptions = {},
  method = 'markers.addBeats',
): Promise<number[]> {
  const item = requireClip(clipId, method, 'clipId')
  if ((item.type !== 'video' && item.type !== 'audio') || !item.mediaId) {
    throw studioError({
      code: 'UNSUPPORTED',
      method,
      message: `clip ${clipId} is a ${item.type} clip; only video and audio clips carry audio to analyse`,
      hint: 'Pass the id of a video or audio clip.',
    })
  }
  const fps = useTimelineSettingsStore.getState().fps
  const span = getItemSourceSpanSeconds(item, fps)
  if (!span) return []

  let times: number[]
  try {
    times = await analyzeMediaBeats(item.mediaId, span, {
      strength: normalizeBeatStrength(options.strength),
    })
  } catch (error) {
    throw studioError({
      code: 'MEDIA_UNAVAILABLE',
      method,
      message: `the audio of clip ${clipId} could not be analysed: ${error instanceof Error ? error.message : String(error)}`,
      hint: 'Check that the clip has an audio track and that its file is available.',
    })
  }

  const current = useItemsStore.getState().itemById[clipId]
  if (!current) {
    throw studioError({
      code: 'NOT_FOUND',
      method,
      message: `clip ${clipId} was removed while its audio was analysed`,
    })
  }
  return beatFramesOnClip(current, times, fps)
}

export function addBeatMarkers(frames: readonly number[]): number[] {
  const taken = new Set(useMarkersStore.getState().markers.map((marker) => marker.frame))
  const fresh = frames.filter((frame) => !taken.has(frame))
  for (const frame of fresh) addMarker(frame)
  return fresh
}

export async function markBeats(clipId: string, options: MarkBeatsOptions = {}): Promise<number[]> {
  const frames = await findBeatFrames(clipId, options)
  const taken = new Set(useMarkersStore.getState().markers.map((marker) => marker.frame))
  if (frames.some((frame) => !taken.has(frame))) {
    transaction('MARKERS_ADD_BEATS', () => addBeatMarkers(frames))
  }
  return frames
}
