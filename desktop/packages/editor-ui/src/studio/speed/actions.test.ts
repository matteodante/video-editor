import { beforeEach, describe, expect, it } from 'vitest'
import type { AudioItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useTimelineCommandStore } from '@/features/timeline/stores/timeline-command-store'
import { applySpeedCurve, canHoldSpeedCurve } from './actions'
import { splitClipTiming, trimClipTiming } from './edits'

function makeTrack(id: string, kind: 'video' | 'audio', order: number): TimelineTrack {
  return {
    id,
    name: kind === 'video' ? 'V1' : 'A1',
    kind,
    order,
    height: 64,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    items: [],
  }
}

function makeVideo(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    id: 'vid-1',
    type: 'video',
    trackId: 'track-v1',
    from: 0,
    durationInFrames: 60,
    label: 'Clip',
    mediaId: 'm1',
    src: 'blob:video',
    sourceStart: 0,
    sourceEnd: 60,
    sourceDuration: 120,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

function makeAudio(overrides: Partial<AudioItem> = {}): AudioItem {
  return {
    id: 'aud-1',
    type: 'audio',
    trackId: 'track-a1',
    from: 0,
    durationInFrames: 60,
    label: 'Clip Audio',
    mediaId: 'm1',
    src: 'blob:audio',
    sourceStart: 0,
    sourceEnd: 60,
    sourceDuration: 120,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

describe('UI-1 speed curve & sub-frame timing Rust contract', () => {
  beforeEach(() => {
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([
      makeTrack('track-v1', 'video', 0),
      makeTrack('track-a1', 'audio', 1),
    ])
    useItemsStore.getState().setItems([])
    useTimelineCommandStore.getState().clearHistory()
  })

  it('restricts canHoldSpeedCurve to non-reversed video items only', () => {
    expect(canHoldSpeedCurve(makeVideo())).toBe(true)
    expect(canHoldSpeedCurve(makeVideo({ isReversed: true }))).toBe(false)
    expect(canHoldSpeedCurve(makeAudio())).toBe(false)
  })

  it('mutes embedded video audio and keeps linked audio free of speedCurve/sourceFrameOffset when applying a speed curve', () => {
    const video = makeVideo({ linkedGroupId: 'grp-1' })
    const audio = makeAudio({ linkedGroupId: 'grp-1' })
    useItemsStore.getState().setItems([video, audio])

    applySpeedCurve('vid-1', {
      keys: [
        { frame: 0, speed: 0.5 },
        { frame: 60, speed: 1.5 },
      ],
    })

    const nextVideo = useItemsStore.getState().itemById['vid-1'] as VideoItem
    const nextAudio = useItemsStore.getState().itemById['aud-1'] as AudioItem

    expect(nextVideo.speedCurve).toBeDefined()
    expect(nextVideo.embeddedAudioMuted).toBe(true)
    expect(nextAudio.speedCurve).toBeUndefined()
    expect(nextAudio.sourceFrameOffset).toBeUndefined()
    expect(nextAudio.durationInFrames).toBe(nextVideo.durationInFrames)
    expect(nextAudio.speed).toBeCloseTo(1, 3)
  })

  it('never writes sourceFrameOffset onto audio items during sub-frame split or start-trim', () => {
    const video = makeVideo({ speed: 0.5, durationInFrames: 60, sourceEnd: 30 })
    const audio = makeAudio({ speed: 0.5, durationInFrames: 60, sourceEnd: 30 })
    useItemsStore.getState().setItems([video, audio])

    expect(splitClipTiming(audio, 1, 30)).toBeNull()
    expect(trimClipTiming(audio, 'start', 1, 59, 30)).toBeNull()
    expect(splitClipTiming(video, 1, 30)?.right.sourceFrameOffset).toEqual({ num: 1, den: 2 })

    const splitAudio = useItemsStore.getState()._splitItem('aud-1', 1)
    expect(splitAudio).not.toBeNull()
    expect(splitAudio!.leftItem.sourceFrameOffset).toBeUndefined()
    expect(splitAudio!.rightItem.sourceFrameOffset).toBeUndefined()

    useItemsStore.getState()._trimItemStart(splitAudio!.rightItem.id, 1)
    const trimmedAudio = useItemsStore.getState().itemById[splitAudio!.rightItem.id]!
    expect(trimmedAudio.sourceFrameOffset).toBeUndefined()
  })
})
