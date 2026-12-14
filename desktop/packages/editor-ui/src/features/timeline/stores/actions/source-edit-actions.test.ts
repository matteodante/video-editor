import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('sonner', () => ({ toast: { warning: vi.fn(), error: vi.fn(), success: vi.fn() } }))
vi.mock('@/features/timeline/deps/media-library-resolver', async () => ({
  getMediaType: (await import('@/features/media-library/utils/validation')).getMediaType,
  resolveMediaUrl: async (mediaId: string) => `blob:${mediaId}`,
}))
vi.mock('@/features/timeline/deps/media-library-service', () => ({
  importMediaLibraryService: async () => ({
    mediaLibraryService: { getThumbnailBlobUrl: async (mediaId: string) => `blob:thumb-${mediaId}` },
  }),
}))

import { toast } from 'sonner'
import type { EditorCommand, HostBridge, SessionBridge } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import type { Transition, TransitionBreakage } from '@/types/transition'
import { onDomainEvent } from '@/shared/utils/domain-events'
import { i18nReady } from '@/i18n'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useEditorStore } from '@/shared/state/editor'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { makeTimelineAudioItem, makeTimelineTrack, makeTimelineVideoItem } from '../../test-helpers'
import { useItemsStore } from '../items-store'
import { useMarkersStore } from '../markers-store'
import { useSessionStore } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useTransitionsStore } from '../transitions-store'
import { performInsertEdit } from './source-edit-actions'
import { clearInOutPoints, setInPoint, setOutPoint } from './marker-actions'

type InsertEdit = Extract<EditorCommand, { op: 'insertEdit' }>

const media: MediaMetadata = {
  id: 'm2',
  storageType: 'path',
  filePath: '/media/two.mp4',
  fileName: 'two.mp4',
  fileSize: 1,
  mimeType: 'video/mp4',
  duration: 10,
  width: 256,
  height: 144,
  fps: 30,
  codec: 'h264',
  bitrate: 1,
  audioCodec: 'aac',
  tags: [],
  createdAt: 0,
  updatedAt: 0,
} as MediaMetadata

const sessionTrack = (id: string, order: number) => ({ id, order, visible: true, muted: false, solo: false, volume: 0 })

/**
 * Items as `editor apply` writes them after inserting source frames 10..40 at frame 30 over a
 * linked pair on V1/A1: left halves keep their passthrough fields; right halves and new clips
 * carry no label, source URL or link.
 */
function itemsAfterInsert(command: InsertEdit): unknown[] {
  const split = command.split_ids ?? {}
  return [
    { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 30, mediaId: 'm1', sourceStart: 0, sourceEnd: 30, sourceFps: 30, sourceDuration: 300, speed: 1, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1' },
    { id: split.c1, type: 'video', trackId: 'v1', from: 60, durationInFrames: 60, mediaId: 'm1', sourceStart: 30, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1, audioSrc: 'embedded' },
    { id: command.video_item_id, type: 'video', trackId: 'v1', from: 30, durationInFrames: 30, mediaId: 'm2', sourceStart: 10, sourceEnd: 40, sourceFps: 30, sourceDuration: 300, sourceWidth: 256, sourceHeight: 144, speed: 1, embeddedAudioMuted: true },
    { id: 'c1a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: 30, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1', sourceEnd: 90, sourceDuration: 300 },
    { id: split.c1a, type: 'audio', trackId: 'a1', from: 60, durationInFrames: 60, mediaId: 'm1', sourceStart: 30, sourceFps: 30, speed: 1 },
    { id: command.audio_item_id, type: 'audio', trackId: 'a1', from: 30, durationInFrames: 30, mediaId: 'm2', sourceStart: 10, sourceFps: 30, speed: 1 },
  ]
}

interface SessionDoc {
  tracks: unknown[]
  items: unknown[]
  inPoint?: number | null
  outPoint?: number | null
  autoMark?: 'in' | 'out' | null
}

/**
 * A session that applies commands through `apply`, with an undo and a redo stack of documents.
 * Its edits and redos report `breakages` as the transitions they removed.
 */
function installSession(
  initial: SessionDoc,
  apply: (command: EditorCommand, doc: SessionDoc) => SessionDoc,
  breakages: readonly object[] = [],
) {
  const sent: { command: EditorCommand; media?: Record<string, string> }[] = []
  const past: SessionDoc[] = []
  const future: SessionDoc[] = []
  let current = initial
  let revision = 1
  const delta = (command: string, removed: readonly object[] = []) => ({
    revision: ++revision,
    command,
    compositionId: null,
    changes: ['items'],
    affectedItemIds: [],
    affectedFrameRanges: [],
    ...(removed.length > 0 ? { transitionBreakages: removed } : {}),
  })
  const bridge = {
    applyCommand: async (command: EditorCommand, _base?: number, mediaPaths?: Record<string, string>) => {
      sent.push({ command, media: mediaPaths })
      const next = apply(command, current)
      past.push(current)
      future.length = 0
      current = next
      return delta(command.op, breakages)
    },
    undo: async () => {
      future.push(current)
      current = past.pop()!
      return delta('undo')
    },
    redo: async () => {
      past.push(current)
      current = future.pop()!
      return delta('redo', breakages)
    },
    projectJson: async () =>
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 256, height: 144, fps: 30 },
        timeline: { ...current, transitions: [], keyframes: [] },
      }),
    onDelta: () => () => {},
  } as unknown as SessionBridge
  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }
  return sent
}

const clipOne = () => [
  makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, mediaId: 'm1', src: 'blob:one', label: 'Clip one', linkedGroupId: 'g1', originId: 'o1', sourceEnd: 90, sourceDuration: 300 }),
  makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, mediaId: 'm1', src: 'blob:one', label: 'Clip one', linkedGroupId: 'g1', originId: 'o1', sourceStart: 0, sourceEnd: 90, sourceDuration: 300, sourceFps: 30 }),
]

const sessionClipOne = () => [
  { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1' },
  { id: 'c1a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1', sourceEnd: 90, sourceDuration: 300 },
]

describe('source monitor edits', () => {
  beforeAll(async () => {
    await i18nReady
  })

  beforeEach(() => {
    vi.mocked(toast.warning).mockClear()
    vi.mocked(toast.error).mockClear()
    vi.mocked(toast.success).mockClear()
    useSessionStore.getState().resetSession()
    useProjectStore.getState().setCurrentProject({
      id: 'proj-source-edit',
      name: 'Source edit',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 256, height: 144, fps: 30 },
    })
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
    useItemsStore.getState().setItems(clipOne())
    useMediaLibraryStore.setState({ mediaById: { m2: media } })
    useEditorStore.setState({
      sourcePreviewMediaId: 'm2',
      sourcePatchVideoEnabled: true,
      sourcePatchAudioEnabled: true,
      sourcePatchVideoTrackId: 'v1',
      sourcePatchAudioTrackId: 'a1',
    })
    useSourcePlayerStore.setState({ inPoint: 10, outPoint: 40, activeSubclipId: null, activeWindow: null })
    useMarkersStore.getState().setInOutPoints(null, null)
    usePlaybackStore.getState().setCurrentFrame(30)
    useSelectionStore.setState({ activeTrackId: null })
    useSessionStore.setState({ sessionOpen: true })
  })

  afterEach(() => {
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    if (g.window?.editorHost) g.window.editorHost = { ...g.window.editorHost, session: undefined }
    useTransitionsStore.getState().setTransitions([])
  })

  function installInsertSession() {
    return installSession(
      { tracks: [sessionTrack('v1', 0), sessionTrack('a1', 1)], items: sessionClipOne() },
      (command, doc) => {
        if (command.op !== 'insertEdit') throw new Error(`unexpected ${command.op}`)
        return { ...doc, items: itemsAfterInsert(command) }
      },
    )
  }

  it('inserts through the session and projects the new pair with its label, source and link', async () => {
    const sent = installInsertSession()

    await performInsertEdit()

    expect(sent).toHaveLength(1)
    const command = sent[0]!.command as InsertEdit
    expect(command).toMatchObject({ op: 'insertEdit', record_in: 30, source: { mediaId: 'm2', sourceIn: 10, sourceOut: 40 } })
    expect(sent[0]!.media).toEqual({ m2: '/media/two.mp4' })

    const byId = useItemsStore.getState().itemById
    const newVideo = byId[command.video_item_id!]
    const newAudio = byId[command.audio_item_id!]
    expect(newVideo).toMatchObject({ from: 30, durationInFrames: 30, label: 'two.mp4', src: 'blob:m2', thumbnailUrl: 'blob:thumb-m2' })
    expect(newAudio).toMatchObject({ from: 30, label: 'two.mp4', src: 'blob:m2', sourceDuration: 300 })
    expect(newVideo!.linkedGroupId).toBeTruthy()
    expect(newVideo!.linkedGroupId).toBe(newAudio!.linkedGroupId)
    expect(byId[command.split_ids!.c1!]).toMatchObject({ from: 60, label: 'Clip one', src: 'blob:one' })

    expect(usePlaybackStore.getState().currentFrame).toBe(60)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    expect(useSessionStore.getState().undoEntries.map((entry) => entry.command.type)).toEqual(['INSERT_EDIT'])
    expect(toast.success).toHaveBeenCalledWith('Insert edit applied')
  })

  it('reports the transitions the edit removed once, not again on its undo or redo', async () => {
    const crossfade = {
      id: 'x1',
      type: 'crossfade',
      presentation: 'fade',
      timing: 'linear',
      leftClipId: 'c1',
      rightClipId: 'c2',
      trackId: 'v1',
      durationInFrames: 10,
      alignment: 0.5,
    } as Transition
    useTransitionsStore.getState().setTransitions([crossfade])
    const breakage = {
      transitionId: 'x1',
      reason: 'not_adjacent',
      message: 'Transition removed: clips no longer meet at the cut',
      affectedClipIds: ['c1', 'c2'],
    }
    installSession(
      { tracks: [sessionTrack('v1', 0), sessionTrack('a1', 1)], items: sessionClipOne() },
      (command, doc) => ({ ...doc, items: itemsAfterInsert(command as InsertEdit) }),
      [breakage],
    )
    const reported: TransitionBreakage[][] = []
    const stop = onDomainEvent('timeline.transitionBreakagesDetected', ({ breakages }) => {
      reported.push(breakages)
    })

    await performInsertEdit()
    await useSessionStore.getState().undo()
    await useSessionStore.getState().redo()
    stop()

    expect(reported).toEqual([[{ ...breakage, transition: crossfade }]])
  })

  it('keeps the display metadata of the new clips across undo and redo', async () => {
    const sent = installInsertSession()
    await performInsertEdit()
    const command = sent[0]!.command as InsertEdit

    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().itemById[command.video_item_id!]).toBeUndefined()

    await useSessionStore.getState().redo()
    const byId = useItemsStore.getState().itemById
    const newVideo = byId[command.video_item_id!]
    const newAudio = byId[command.audio_item_id!]
    expect(newVideo).toMatchObject({ label: 'two.mp4', src: 'blob:m2', thumbnailUrl: 'blob:thumb-m2' })
    expect(newAudio).toMatchObject({ label: 'two.mp4', src: 'blob:m2' })
    expect(newVideo!.linkedGroupId).toBe(newAudio!.linkedGroupId)
    expect(byId[command.split_ids!.c1!]).toMatchObject({ label: 'Clip one', src: 'blob:one' })
  })

  it('refuses to edit without an open session and leaves no undo step', async () => {
    const sent = installInsertSession()
    useSessionStore.setState({ sessionOpen: false })

    await performInsertEdit()

    expect(sent).toEqual([])
    expect(useSessionStore.getState().undoEntries).toEqual([])
    expect(toast.error).toHaveBeenCalledWith('The edit could not be applied')
  })

  it('ignores a second edit while one is in flight', async () => {
    const sent = installInsertSession()

    await Promise.all([performInsertEdit(), performInsertEdit()])

    expect(sent).toHaveLength(1)
  })

  it('requests a missing audio track atomically and leaves no tracks or undo steps when the session rejects the edit', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([])
    useEditorStore.setState({ sourcePatchAudioTrackId: null })
    const sent = installSession({ tracks: [sessionTrack('v1', 0)], items: [] }, (command) => {
      if (command.op !== 'insertEdit') throw new Error(`unexpected ${command.op}`)
      throw new Error('insertEdit: source media is offline')
    })

    await performInsertEdit()

    expect(sent.map((entry) => entry.command.op)).toEqual(['insertEdit'])
    const command = sent[0]!.command as InsertEdit
    expect(command.new_tracks).toHaveLength(1)
    expect(command.audio_track_id).toBe(command.new_tracks![0]!.id)
    expect(useItemsStore.getState().tracks.map((track) => track.id)).toEqual(['v1'])
    expect(useSessionStore.getState().undoEntries).toEqual([])
    expect(toast.error).toHaveBeenCalledWith('The edit could not be applied', { description: 'insertEdit: source media is offline' })
    expect(toast.success).not.toHaveBeenCalled()
  })

  it('creates a missing audio track and inserts clips in one atomic undo step (#11)', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([])
    useEditorStore.setState({ sourcePatchAudioTrackId: null })
    const sent = installSession({ tracks: [sessionTrack('v1', 0)], items: [] }, (command, doc) => {
      if (command.op !== 'insertEdit') throw new Error(`unexpected ${command.op}`)
      const addedTracks = (command.new_tracks ?? []).map((track) => ({
        ...sessionTrack(track.id, track.order),
        kind: 'video',
      }))
      return {
        tracks: [...doc.tracks, ...addedTracks],
        items: [
          { id: command.video_item_id, type: 'video', trackId: 'v1', from: 30, durationInFrames: 30, mediaId: 'm2', sourceStart: 10, sourceEnd: 40, sourceFps: 30, sourceDuration: 300, speed: 1 },
          { id: command.audio_item_id, type: 'audio', trackId: command.audio_track_id, from: 30, durationInFrames: 30, mediaId: 'm2', sourceStart: 10, sourceFps: 30, speed: 1 },
        ],
      }
    })

    await performInsertEdit()

    expect(sent).toHaveLength(1)
    const command = sent[0]!.command as InsertEdit
    const tracks = useItemsStore.getState().tracks
    expect(tracks).toHaveLength(2)
    expect(tracks[1]).toMatchObject({ kind: 'audio', name: 'A1' })
    expect(useSessionStore.getState().undoEntries.map((entry) => entry.command.type)).toEqual(['INSERT_EDIT'])

    // A single Ctrl+Z must remove both the inserted clips and the newly created track cleanly.
    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().tracks.map((track) => track.id)).toEqual(['v1'])
    expect(useItemsStore.getState().items).toEqual([])
    expect(useSessionStore.getState().undoEntries).toEqual([])

    // A single redo restores both the track (with its audio display metadata) and the clips.
    await useSessionStore.getState().redo()
    expect(useItemsStore.getState().tracks).toHaveLength(2)
    expect(useItemsStore.getState().tracks[1]).toMatchObject({ kind: 'audio', name: 'A1' })
    expect(useItemsStore.getState().itemById[command.video_item_id!]).toBeDefined()
    expect(useItemsStore.getState().itemById[command.audio_item_id!]).toBeDefined()
  })

  it('inserts a Lottie source through the session', async () => {
    const sent = installSession(
      { tracks: [sessionTrack('v1', 0), sessionTrack('a1', 1)], items: sessionClipOne() },
      (command, doc) => {
        if (command.op !== 'insertEdit') throw new Error(`unexpected ${command.op}`)
        const lottie = { id: command.video_item_id, type: 'lottie', trackId: 'v1', from: 30, durationInFrames: 30, mediaId: 'm2', frameRate: 30, totalFrames: 300, loop: true, sourceWidth: 256, sourceHeight: 144 }
        return { ...doc, items: [...doc.items, lottie] }
      },
    )
    useMediaLibraryStore.setState({ mediaById: { m2: { ...media, mimeType: 'application/lottie+json', fileName: 'anim.json', audioCodec: undefined } } })

    await performInsertEdit()

    expect(sent).toHaveLength(1)
    const command = sent[0]!.command as InsertEdit
    expect(command.source).toMatchObject({ mediaId: 'm2', kind: 'lottie', sourceIn: 10, sourceOut: 40, sourceFps: 30, sourceDuration: 300 })
    expect(command).not.toHaveProperty('audio_item_id')
    expect(useItemsStore.getState().itemById[command.video_item_id!]).toMatchObject({ type: 'lottie', from: 30, label: 'anim.json' })
    expect(toast.warning).not.toHaveBeenCalled()
  })

  it('asks for a timeline range before a fit to fill edit', async () => {
    const sent = installInsertSession()

    await performInsertEdit('fitToFill')

    expect(sent).toEqual([])
    expect(toast.warning).toHaveBeenCalledWith('Fit to fill needs a timeline In point and Out point')
  })

  describe('timeline marks the editor fills in', () => {
    type SessionItem = { id: string; from: number; durationInFrames: number; sourceStart?: number; [key: string]: unknown }

    /** Inserts like the session: cuts what spans the record In and ripples everything after it. */
    function rippleInsert(command: InsertEdit, doc: SessionDoc): SessionDoc {
      const frames = command.source.sourceOut! - command.source.sourceIn!
      const at = command.record_in ?? command.record_out! - frames
      const items = (doc.items as SessionItem[]).flatMap((item) => {
        const end = item.from + item.durationInFrames
        if (item.from >= at) return [{ ...item, from: item.from + frames }]
        if (end <= at) return [item]
        const right = { ...item, id: command.split_ids![item.id]!, from: at + frames, durationInFrames: end - at, sourceStart: (item.sourceStart ?? 0) + at - item.from }
        return [{ ...item, durationInFrames: at - item.from }, right]
      })
      const placed = { from: at, durationInFrames: frames, mediaId: 'm2', sourceStart: command.source.sourceIn!, sourceFps: 30, speed: 1 }
      items.push({ ...placed, id: command.video_item_id!, type: 'video', trackId: command.video_track_id!, sourceEnd: command.source.sourceOut!, sourceDuration: 300 })
      items.push({ ...placed, id: command.audio_item_id!, type: 'audio', trackId: command.audio_track_id! })
      return { ...doc, items }
    }

    /** A linked pair on V1/A1 that runs `frames` long, in the stores and in the session. */
    function installLongTimeline(frames: number) {
      useItemsStore.getState().setItems([
        makeTimelineVideoItem({ id: 'long', trackId: 'v1', durationInFrames: frames, mediaId: 'm1', sourceEnd: frames, sourceDuration: 1000 }),
        makeTimelineAudioItem({ id: 'long-a', trackId: 'a1', durationInFrames: frames, mediaId: 'm1', sourceStart: 0, sourceEnd: frames, sourceDuration: 1000, sourceFps: 30 }),
      ])
      return installSession(
        {
          tracks: [sessionTrack('v1', 0), sessionTrack('a1', 1)],
          items: [
            { id: 'long', type: 'video', trackId: 'v1', from: 0, durationInFrames: frames, mediaId: 'm1', sourceStart: 0, sourceEnd: frames, sourceFps: 30, sourceDuration: 1000, speed: 1 },
            { id: 'long-a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: frames, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1 },
          ],
        },
        (command, doc) => {
          if (command.op === 'setTimelineInOut') {
            const next = { ...doc } as Record<string, unknown>
            if (command.in_point != null) next.inPoint = command.in_point
            else delete next.inPoint
            if (command.out_point != null) next.outPoint = command.out_point
            else delete next.outPoint
            if (command.auto_mark != null) next.autoMark = command.auto_mark
            else delete next.autoMark
            return next as unknown as typeof doc
          }
          if (command.op !== 'insertEdit') throw new Error(`unexpected ${command.op}`)
          return rippleInsert(command, doc)
        },
      )
    }

    it('inserts at a timeline In twice without taking the filled-in Out as a record Out', async () => {
      const sent = installLongTimeline(300)
      setInPoint(100)
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 100, outPoint: 300, autoMark: 'out' })

      await performInsertEdit()
      // The first insert grows the timeline past the filled-in Out, and its projection keeps the flag.
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 100, outPoint: 300, autoMark: 'out' })
      await performInsertEdit()

      const inserts = sent.filter(({ command }) => command.op === 'insertEdit')
      expect(inserts).toHaveLength(2)
      for (const { command } of inserts) {
        expect(command).toMatchObject({ op: 'insertEdit', record_in: 100, source: { sourceIn: 10, sourceOut: 40 } })
        expect(command).not.toHaveProperty('record_out')
        expect(command).not.toHaveProperty('fit')
      }
    })

    it('backtimes the source range against a lone timeline Out instead of filling 0..Out', async () => {
      const sent = installLongTimeline(700)
      useSourcePlayerStore.setState({ inPoint: 100, outPoint: 250 })
      setOutPoint(600)
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 0, outPoint: 600, autoMark: 'in' })

      await performInsertEdit()

      const inserts = sent.filter(({ command }) => command.op === 'insertEdit')
      expect(inserts).toHaveLength(1)
      const command = inserts[0]!.command as InsertEdit
      expect(command).toMatchObject({ record_out: 600, source: { sourceIn: 100, sourceOut: 250 } })
      expect(command).not.toHaveProperty('record_in')
      expect(command).not.toHaveProperty('fit')
    })

    it('sends a mark the user sets over a filled-in one, and undo, redo and clear restore the flag', async () => {
      installLongTimeline(300)
      setInPoint(100)
      setOutPoint(250)
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 100, outPoint: 250, autoMark: null })

      await useSessionStore.getState().undo()
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 100, outPoint: 300, autoMark: 'out' })
      await useSessionStore.getState().redo()
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 100, outPoint: 250, autoMark: null })

      await useSessionStore.getState().undo()
      clearInOutPoints()
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: null, outPoint: null, autoMark: null })
      await useSessionStore.getState().undo()
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 100, outPoint: 300, autoMark: 'out' })
    })

    it('keeps the flag of a filled-in mark the user moves past the other one', async () => {
      installLongTimeline(300)
      setOutPoint(200)
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 0, outPoint: 200, autoMark: 'in' })
      setOutPoint(150)
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 0, outPoint: 150, autoMark: 'in' })
      setInPoint(180)
      expect(useMarkersStore.getState()).toMatchObject({ inPoint: 180, outPoint: 300, autoMark: 'out' })
    })
  })
})
