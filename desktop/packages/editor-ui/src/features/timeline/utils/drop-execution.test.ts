import { afterEach, expect, it, vi } from 'vitest'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { makeTimelineMedia, makeTimelineTrack } from '../test-helpers'
import {
  applyResolvedTimelineDrop,
  prepareTimelineMediaDrop,
  type DroppedMediaEntry,
} from './drop-execution'
import { buildDroppedMediaTimelineItems } from './dropped-media'
import { planTrackMediaDropPlacements } from './track-media-drop'

const video: DroppedMediaEntry = {
  media: makeTimelineMedia({ duration: 2, fps: 30, audioCodec: 'aac' }),
  mediaType: 'video',
  mediaId: 'video',
  label: 'clip.mp4',
}

afterEach(() => {
  useTimelineSettingsStore.setState(useTimelineSettingsStore.getInitialState())
})

it.each([30, 60])('keeps the drop at one second after choosing %i fps', (fps) => {
  useTimelineSettingsStore.getState().setFps(fps)
  const drop = prepareTimelineMediaDrop([video], 60, 60)
  expect(drop.timelineFps).toBe(fps)
  expect(drop.dropFrame).toBe(fps)
  expect(drop.entries[0]?.durationInFrames).toBe(fps * 2)
})

it.each([true, false])(
  'counts linked video and audio as one placement with extra WAV: %s',
  (mixed) => {
    const wav: DroppedMediaEntry = {
      media: makeTimelineMedia({ id: 'wav', mimeType: 'audio/wav' }),
      mediaType: 'audio',
      mediaId: 'wav',
      label: 'extra.wav',
    }
    const sources = mixed ? [video, wav] : [video, video]
    const tracks = [
      makeTimelineTrack({ kind: 'video' }),
      makeTimelineTrack({ id: 'a1', kind: 'audio', order: 1 }),
    ]
    const drop = prepareTimelineMediaDrop(sources, 0, 30)
    const plan = planTrackMediaDropPlacements({
      ...drop,
      tracks,
      existingItems: [],
      dropTargetTrackId: tracks[0]!.id,
    })
    const items = plan.plannedItems.flatMap(({ entry, placements, linkVideoAudio }) =>
      buildDroppedMediaTimelineItems({
        ...entry.payload,
        timelineFps: drop.timelineFps,
        blobUrl: 'blob:clip',
        canvasWidth: 1920,
        canvasHeight: 1080,
        linkVideoAudio,
        placement: { primary: placements[0]!, linkedAudio: placements[1] },
      }),
    )
    const notify = { warning: vi.fn(), error: vi.fn() }
    const addItems = vi.fn()
    applyResolvedTimelineDrop({
      addItem: vi.fn(),
      addItems,
      currentTracks: tracks,
      setTracks: vi.fn(),
      dropResult: { tracks: plan.tracks, items },
      notify,
      requestedCount: sources.length,
      emptyMessage: 'No placements',
      partialFailureLabel: 'Dropped files',
    })
    expect(addItems).toHaveBeenCalledWith(items)
    expect(items.map((item) => item.type)).toEqual(
      mixed ? ['video', 'audio'] : ['video', 'audio', 'video', 'audio'],
    )
    if (mixed) expect(notify.warning).toHaveBeenCalledWith(expect.stringContaining('1/2'))
    else expect(notify.warning).not.toHaveBeenCalled()
  },
)
