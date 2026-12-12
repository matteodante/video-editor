import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { EditorCommand, HostBridge, SessionBridge } from '@editor/host-bridge'
import type { AudioItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { applySpeedCurve, canHoldSpeedCurve, setSpeedCurve } from './actions'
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
    useSessionStore.getState().resetSession()
    useProjectStore.getState().setCurrentProject({
      id: 'proj-speed',
      name: 'Speed',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1280, height: 720, fps: 30 },
    })
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([
      makeTrack('track-v1', 'video', 0),
      makeTrack('track-a1', 'audio', 1),
    ])
    useItemsStore.getState().setItems([])
    useSessionStore.setState({ sessionOpen: true })
  })

  afterEach(() => {
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    if (g.window?.editorHost) delete (g.window.editorHost as Record<string, unknown>).session
  })

  it('restricts canHoldSpeedCurve to non-reversed video items only', () => {
    expect(canHoldSpeedCurve(makeVideo())).toBe(true)
    expect(canHoldSpeedCurve(makeVideo({ isReversed: true }))).toBe(false)
    expect(canHoldSpeedCurve(makeAudio())).toBe(false)
  })

  it('dispatches authoritative setSpeedCurve command with linked companions and projects engine result', async () => {
    const video = makeVideo({ linkedGroupId: 'grp-1' })
    const audio = makeAudio({ linkedGroupId: 'grp-1' })
    useItemsStore.getState().setItems([video, audio])

    const sent: EditorCommand[] = []
    const bridge = {
      applyCommand: async (command: EditorCommand) => {
        sent.push(command)
        return {
          revision: 2,
          command: command.op,
          compositionId: null,
          changes: ['items'],
          affectedItemIds: ['vid-1', 'aud-1'],
          affectedFrameRanges: [],
        }
      },
      projectJson: async () =>
        JSON.stringify({
          schemaVersion: '2.1',
          metadata: { width: 1280, height: 720, fps: 30 },
          timeline: {
            tracks: [
              { id: 'track-v1', order: 0, visible: true, muted: false, solo: false, volume: 0 },
              { id: 'track-a1', order: 1, visible: true, muted: false, solo: false, volume: 0 },
            ],
            items: [
              {
                ...video,
                speedCurve: { keys: [{ frame: 0, speed: 0.5 }, { frame: 60, speed: 1.5 }] },
                embeddedAudioMuted: true,
              },
              { ...audio },
            ],
            transitions: [],
            keyframes: [],
          },
        }),
      onDelta: () => () => {},
    } as unknown as SessionBridge
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    g.window ??= {}
    g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }

    await applySpeedCurve('vid-1', {
      keys: [
        { frame: 0, speed: 0.5 },
        { frame: 60, speed: 1.5 },
      ],
    })

    expect(sent).toEqual([
      {
        op: 'setSpeedCurve',
        composition_id: undefined,
        item_id: 'vid-1',
        keys: [
          { frame: 0, speed: 0.5 },
          { frame: 60, speed: 1.5 },
        ],
        linked_item_ids: ['aud-1'],
        locked_track_ids: [],
      },
    ])
    const nextVideo = useItemsStore.getState().itemById['vid-1'] as VideoItem
    const nextAudio = useItemsStore.getState().itemById['aud-1'] as AudioItem
    expect(nextVideo.speedCurve).toBeDefined()
    expect(nextVideo.embeddedAudioMuted).toBe(true)
    expect(nextAudio.speedCurve).toBeUndefined()
    expect(nextAudio.sourceFrameOffset).toBeUndefined()

    await setSpeedCurve('vid-1', null)
    expect(sent[1]).toMatchObject({ op: 'setSpeedCurve', item_id: 'vid-1', keys: null })
  })

  it('keeps pure timing preview helpers scoped to video items only', () => {
    const video = makeVideo({ speed: 0.5, durationInFrames: 60, sourceEnd: 30 })
    const audio = makeAudio({ speed: 0.5, durationInFrames: 60, sourceEnd: 30 })

    expect(splitClipTiming(audio, 1, 30)).toBeNull()
    expect(trimClipTiming(audio, 'start', 1, 59, 30)).toBeNull()
    expect(splitClipTiming(video, 1, 30)?.right.sourceFrameOffset).toEqual({ num: 1, den: 2 })
  })
})
