import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { CaptionsBridge, EditorCommand, HostBridge, SubtitleCue } from '@editor/host-bridge'
import type { MediaTranscript } from '@/types/storage'
import type { AudioItem, SubtitleSegmentItem, TimelineItem } from '@/types/timeline'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  makeTimelineVideoItem,
} from '@/features/timeline/test-helpers'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  addCaptionFileToTimeline,
  bridgeErrorMessage,
  openCaptionFile,
  saveCaptionFile,
  transcriptCues,
} from './caption-transfer'

const stored = vi.hoisted(() => new Map<string, MediaTranscript>())

vi.mock('@/features/media-library/services/media-transcription-service', () => ({
  mediaTranscriptionService: {
    getTranscriptMediaIds: vi.fn(async (ids: string[]) => new Set(ids.filter((id) => stored.has(id)))),
    getTranscript: vi.fn(async (id: string) => stored.get(id)),
  },
}))

function transcript(mediaId: string): MediaTranscript {
  return {
    id: mediaId,
    mediaId,
    model: 'whisper-small',
    language: 'en',
    text: 'hello there',
    segments: [
      {
        text: 'hello there',
        start: 0.5,
        end: 1.5,
        words: [
          { text: 'hello', start: 0.5, end: 0.9 },
          { text: 'there', start: 1, end: 1.5, confidence: 0.9 },
        ],
      },
    ],
    createdAt: 0,
    updatedAt: 0,
  }
}

function audio(id: string, mediaId: string): AudioItem {
  return { id, type: 'audio', trackId: 't2', from: 0, durationInFrames: 60, label: id, src: '', mediaId }
}

type TestWindow = { window?: { editorHost?: { -readonly [K in keyof HostBridge]?: HostBridge[K] } } }

function fakeCaptions(overrides: Partial<CaptionsBridge> = {}): CaptionsBridge {
  const captions: CaptionsBridge = {
    openFile: vi.fn(async () => null),
    forTimeline: vi.fn(async () => [{ start: 2, end: 2.4, text: 'hello there' }]),
    saveFile: vi.fn(async () => '/Volumes/SSD/out.vtt'),
    writeBeside: vi.fn(async () => '/Volumes/SSD/out.srt'),
    ...overrides,
  }
  const g = globalThis as unknown as TestWindow
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), captions }
  return captions
}

function setProject(name: string) {
  useProjectStore.getState().setCurrentProject({
    id: 'captions-project',
    name,
    description: '',
    createdAt: 0,
    updatedAt: 0,
    duration: 0,
    metadata: { width: 1920, height: 1080, fps: 30 },
  })
}

beforeEach(() => {
  stored.clear()
  useSessionStore.getState().resetSession()
  useCompositionNavigationStore.setState({ mainHolder: null })
  useTimelineSettingsStore.getState().setFps(30)
  useItemsStore.getState().setTracks([
    makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 }),
    makeTimelineTrack({ id: 't2', name: 'A1', kind: 'audio', order: 1 }),
  ])
  useItemsStore.getState().setItems([])
  setProject('Captions')
})

afterEach(() => {
  delete (globalThis as unknown as TestWindow).window?.editorHost?.captions
})

describe('export', () => {
  it("sends the engine each timeline media's stored transcript once and saves under the project name", async () => {
    stored.set('m1', transcript('m1'))
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'v1', trackId: 't1', mediaId: 'm1' }),
      audio('a1', 'm1'),
      makeTimelineVideoItem({ id: 'v2', trackId: 't1', from: 60, mediaId: 'm2' }),
    ])
    const captions = fakeCaptions()

    const cues = await transcriptCues()

    expect(captions.forTimeline).toHaveBeenCalledTimes(1)
    expect(captions.forTimeline).toHaveBeenCalledWith([
      {
        mediaId: 'm1',
        transcript: {
          language: 'en',
          segments: [
            {
              text: 'hello there',
              start: 0.5,
              end: 1.5,
              words: [
                { text: 'hello', start: 0.5, end: 0.9 },
                { text: 'there', start: 1, end: 1.5, confidence: 0.9 },
              ],
            },
          ],
        },
      },
    ])
    expect(cues).toEqual([{ start: 2, end: 2.4, text: 'hello there' }])

    setProject('Trip: day/one')
    await expect(saveCaptionFile(cues, 'vtt')).resolves.toBe('/Volumes/SSD/out.vtt')
    expect(captions.saveFile).toHaveBeenCalledWith(cues, 'vtt', 'Trip- day-one.vtt')
  })

  it('reads the main timeline while a composition is open', async () => {
    stored.set('main-media', transcript('main-media'))
    stored.set('nested-media', transcript('nested-media'))
    useItemsStore.getState().setItems([makeTimelineVideoItem({ id: 'n1', trackId: 't1', mediaId: 'nested-media' })])
    useCompositionNavigationStore.setState({
      mainHolder: {
        items: [makeTimelineVideoItem({ id: 'v1', trackId: 't1', mediaId: 'main-media' })],
        tracks: [makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })],
      } as never,
    })
    const captions = fakeCaptions()

    await transcriptCues()

    const sent = vi.mocked(captions.forTimeline).mock.calls[0]?.[0]
    expect(sent?.map((entry) => entry.mediaId)).toEqual(['main-media'])
  })

  it('does not call the engine when no timeline media has a transcript', async () => {
    useItemsStore.getState().setItems([makeTimelineVideoItem({ id: 'v1', trackId: 't1', mediaId: 'm1' })])
    const captions = fakeCaptions()

    await expect(transcriptCues()).resolves.toEqual([])
    expect(captions.forTimeline).not.toHaveBeenCalled()
  })
})

describe('import', () => {
  it("shows the engine's parse error without Electron's wrapper", async () => {
    fakeCaptions({
      openFile: vi.fn(async () => {
        throw new Error(
          "Error invoking remote method 'editor:captions:openFile': Error: line 3: bad timestamp `00:00:xx`",
        )
      }),
    })

    const error = await openCaptionFile().catch((e: unknown) => e)

    expect(bridgeErrorMessage(error)).toBe('line 3: bad timestamp `00:00:xx`')
  })

  it('adds the cues on a new top track as one undoable session edit', async () => {
    useItemsStore.getState().setItems([makeTimelineVideoItem({ id: 'v1', trackId: 't1', mediaId: 'm1' })])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: EditorCommand[] = []
    const original = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, base, media) => {
      sent.push(typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command)
      return original(command, base, media)
    })
    await useSessionStore.getState().flush()
    const cues: SubtitleCue[] = [
      { start: 1, end: 2.5, text: 'Hello' },
      { start: 3, end: 4, text: 'World' },
    ]

    const added = addCaptionFileToTimeline({ path: '/Volumes/SSD/clip0.srt', format: 'srt', cues })
    await useSessionStore.getState().flush()

    expect(sent).toHaveLength(1)
    expect(added).not.toBeNull()
    const { itemId, trackId } = added!
    const { tracks, itemById } = useItemsStore.getState()
    const newTrack = tracks.find((track) => track.id === trackId)
    expect(['t1', 't2']).not.toContain(trackId)
    expect(newTrack!.order).toBeLessThan(Math.min(...tracks.filter((t) => t.id !== trackId).map((t) => t.order)))
    const item = itemById[itemId] as SubtitleSegmentItem
    expect(item).toMatchObject({ type: 'subtitle', trackId, from: 30, durationInFrames: 90, label: 'clip0.srt' })
    expect(item.cues.map((cue) => [cue.startSeconds, cue.endSeconds, cue.text])).toEqual([
      [0, 1.5, 'Hello'],
      [2, 3, 'World'],
    ])
    expect(itemById.v1).toBeDefined()

    await useSessionStore.getState().undo()

    const afterUndo = useItemsStore.getState()
    expect(afterUndo.itemById[itemId]).toBeUndefined()
    expect(afterUndo.tracks.map((track) => track.id)).not.toContain(trackId)
    expect(afterUndo.items.map((i: TimelineItem) => i.id)).toEqual(['v1'])
  })
})
