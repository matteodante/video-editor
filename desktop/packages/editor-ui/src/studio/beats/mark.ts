import type { SongBeats } from '@editor/host-bridge'
import type { ProjectMarker, TimelineItem } from '@/types/timeline'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { addMarkers } from '@/features/timeline/stores/actions/marker-actions'
import { sourceSecondsToTimelineFrame } from '@/features/timeline/utils/media-item-frames'
import { askEngine } from '@/studio/ask-engine'
import { requireClip, requireMedia } from '@/studio/sdk/context'
import { studioError } from '@/studio/sdk/errors'
import { transaction } from '@/studio/sdk/transaction'
import type { ClipBeats } from '@/studio/sdk/types'

export type BeatMarkMode = 'beats' | 'bars' | 'strong'

const BEAT_COLOR = '#3B82F6'
const BAR_COLOR = '#F59E0B'
/** Beats with normalized onset strength at or above this value count as strong beats. */
export const STRONG_BEAT_THRESHOLD = 0.65

/** The frames a clip plays `sourceSeconds` at, in order, carrying each beat's strength across filtering, reversal and deduplication. */
function framesWithStrengthsOnClip(
  item: TimelineItem,
  sourceSeconds: readonly number[],
  strengths: readonly number[] | undefined,
  fps: number,
): { frames: number[]; strengths: number[] } {
  const hasStrengths = Array.isArray(strengths) && strengths.length > 0
  const byFrame = new Map<number, number>()
  for (let i = 0; i < sourceSeconds.length; i += 1) {
    const frame = sourceSecondsToTimelineFrame(item, sourceSeconds[i]!, fps)
    if (frame < item.from || frame >= item.from + item.durationInFrames) continue
    const strength = hasStrengths && Number.isFinite(strengths[i]) ? Number(strengths[i]) : 0
    const prev = byFrame.get(frame)
    if (prev === undefined || strength > prev) {
      byFrame.set(frame, strength)
    }
  }
  const sorted = [...byFrame.entries()].toSorted((a, b) => a[0] - b[0])
  return {
    frames: sorted.map(([frame]) => frame),
    strengths: sorted.map(([, strength]) => strength),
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
    found = await askEngine(media, 'beats', (ai, absPath) => ai.songBeats(absPath))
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
  const mappedBeats = framesWithStrengthsOnClip(current, found?.beats ?? [], found?.strengths, fps)
  const mappedBars = framesWithStrengthsOnClip(current, found?.bars ?? [], undefined, fps)
  return {
    beats: mappedBeats.frames,
    bars: mappedBars.frames,
    strengths: mappedBeats.strengths,
  }
}

/** The beat frames matching `mode`: all beats, bars only, or strong beats (`strength >= STRONG_BEAT_THRESHOLD`). */
export function selectBeatFrames({ beats, bars, strengths }: ClipBeats, mode: BeatMarkMode = 'beats'): number[] {
  if (mode === 'bars') return bars
  if (mode === 'strong') {
    return beats.filter((_, i) => (strengths?.[i] ?? 0) >= STRONG_BEAT_THRESHOLD)
  }
  return beats
}

/** A marker for each selected beat on a frame that has none yet; the ones that start a bar have their own colour. */
export function newBeatMarkers(found: ClipBeats, mode: BeatMarkMode = 'beats'): ProjectMarker[] {
  const taken = new Set(useMarkersStore.getState().markers.map((marker) => marker.frame))
  const barFrames = new Set(found.bars)
  return selectBeatFrames(found, mode)
    .filter((frame) => !taken.has(frame))
    .map((frame) => ({
      id: crypto.randomUUID(),
      frame,
      color: barFrames.has(frame) ? BAR_COLOR : BEAT_COLOR,
    }))
}

/** Marks the beats of a clip's sound, as one undo step. */
export async function markBeats(clipId: string, mode: BeatMarkMode = 'beats'): Promise<ClipBeats> {
  const found = await findClipBeats(clipId, 'markers.addBeats')
  const markers = newBeatMarkers(found, mode)
  if (markers.length > 0) transaction('MARKERS_ADD_BEATS', () => addMarkers(markers))
  return found
}
