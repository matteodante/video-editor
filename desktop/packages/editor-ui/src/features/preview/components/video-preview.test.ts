import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { HostBridge, StreamInfo } from '@editor/host-bridge'
import type { CanonicalProjectDoc } from '@/features/timeline/stores/session-projection'
import {
  buildVideoPreviewDocument,
  createPreviewOpenSession,
  createPreviewTransportController,
  getEffectivePreviewProjectConfig,
  resolveVideoPreviewSeekFrame,
  type OpenedPreviewState,
  type PreviewBox,
} from './video-preview'
import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore, useKeyframesStore, useSessionStore, useTransitionsStore } from '@/features/preview/deps/timeline-store'
import { useCornerPinStore } from '@/features/preview/stores/corner-pin-store'
import { useGizmoStore } from '@/features/preview/stores/gizmo-store'
import { buildLivePreviewCommand } from './video-preview-live-command'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import {
  cancelRamPreviewSession,
  startRamPreviewSession,
  usePreviewCacheStore,
} from '@/shared/state/preview-cache'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { Project } from '@/types/project'

function makeTrack(id: string, name = 'V1'): TimelineTrack {
  return {
    id,
    name,
    height: 60,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    order: 0,
    kind: 'video',
    items: [],
  }
}

function makeShapeItem(id: string, trackId: string, from = 0, durationInFrames = 60): TimelineItem {
  return {
    id,
    type: 'shape',
    shapeType: 'rectangle',
    trackId,
    from,
    durationInFrames,
    label: id,
    fillColor: '#ff0000',
  } as TimelineItem
}

function resetStores() {
  usePlaybackStore.setState({
    currentFrame: 0,
    currentFrameEpoch: 0,
    isPlaying: false,
    playbackRate: 1,
    transportMode: 'normal',
    playbackScrubResumeTransport: null,
    previewFrame: null,
    previewFrameEpoch: 0,
    frameUpdateEpoch: 0,
    previewItemId: null,
    masterBusDb: 0,
    busAudioEq: undefined,
  })
  useCompositionNavigationStore.setState({
    breadcrumbs: [{ compositionId: null, label: 'Main Timeline' }],
    activeCompositionId: null,
    stashStack: [],
    mainHolder: null,
  })
  useItemsStore.getState().setTracks([])
  useItemsStore.getState().setItems([])
  useTransitionsStore.getState().setTransitions([])
  useKeyframesStore.getState().setKeyframes([])
  useCompositionsStore.getState().setCompositions([])
  useMarkersStore.getState().setMarkers([])
  useMarkersStore.getState().setInOutPoints(null, null)
  useTimelineSettingsStore.getState().setTimelineLoading(false)
  useGizmoStore.setState({ activeGizmo: null, previewTransform: null, preview: null })
}

describe('VideoPreview active composition serialization (Bug 1)', () => {
  beforeEach(() => {
    resetStores()
    const project: Project = {
      id: 'proj-1',
      name: 'Test Project',
      description: '',
      duration: 0,
      createdAt: 1,
      updatedAt: 1,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    }
    useProjectStore.getState().setCurrentProject(project)
  })

  it('serializes Main when activeCompositionId is null, and active composition live state as root timeline on enterComposition and switchToSequence', () => {
    const mainTrack = makeTrack('t-main')
    const mainItem = makeShapeItem('main-clip', 't-main', 0, 90)
    const nestedSub = {
      id: 'sub-nested',
      name: 'Nested',
      editorKind: 'sequence' as const,
      items: [makeShapeItem('nested-item', 't-nested', 0, 20)],
      tracks: [makeTrack('t-nested')],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 640,
      height: 360,
      durationInFrames: 20,
    }
    const compoundComp = {
      id: 'comp-1',
      name: 'Compound 1',
      editorKind: 'sequence' as const,
      items: [
        makeShapeItem('comp-item-1', 't-comp', 0, 45),
        {
          id: 'nested-ref',
          type: 'composition',
          compositionId: 'sub-nested',
          trackId: 't-comp',
          from: 45,
          durationInFrames: 20,
          label: 'Nested',
          compositionWidth: 640,
          compositionHeight: 360,
        } as TimelineItem,
      ],
      tracks: [makeTrack('t-comp')],
      transitions: [],
      keyframes: [],
      fps: 60,
      width: 1080,
      height: 1920,
      durationInFrames: 65,
      backgroundColor: '#112233',
    }
    const seqTab = {
      id: 'seq-1',
      name: 'Sequence Tab',
      editorKind: 'sequence' as const,
      items: [makeShapeItem('seq-item-1', 't-seq', 0, 120)],
      tracks: [makeTrack('t-seq')],
      transitions: [],
      keyframes: [],
      fps: 24,
      width: 1280,
      height: 720,
      durationInFrames: 120,
    }

    useItemsStore.getState().setTracks([mainTrack])
    useItemsStore.getState().setItems([mainItem])
    useCompositionsStore.getState().setCompositions([compoundComp, nestedSub, seqTab])

    const mainDoc = buildVideoPreviewDocument()
    expect(mainDoc?.timeline.items.map((i) => i.id)).toEqual(['main-clip'])
    expect((mainDoc?.metadata as { width: number; fps: number }).width).toBe(1920)
    expect((mainDoc?.metadata as { width: number; fps: number }).fps).toBe(30)

    useCompositionNavigationStore.getState().enterComposition('comp-1', 'Compound 1')
    const liveCompItem = makeShapeItem('comp-item-live', 't-comp', 5, 30)
    useItemsStore.getState().setItems([...useItemsStore.getState().items, liveCompItem])

    const compDoc = buildVideoPreviewDocument()
    expect(compDoc?.timeline.items.map((i) => i.id)).toEqual([
      'comp-item-1',
      'nested-ref',
      'comp-item-live',
    ])
    expect(compDoc?.timeline.compositions?.map((c) => c.id)).toContain('sub-nested')
    expect(compDoc?.metadata).toMatchObject({
      width: 1080,
      height: 1920,
      fps: 60,
      backgroundColor: '#112233',
    })

    const effectiveConfig = getEffectivePreviewProjectConfig(
      { width: 1920, height: 1080, backgroundColor: '#000000' },
      useCompositionsStore.getState().compositionById['comp-1'],
      30,
    )
    expect(effectiveConfig).toEqual({
      effectiveProject: { width: 1080, height: 1920, backgroundColor: '#112233' },
      effectiveFps: 60,
    })

    useCompositionNavigationStore.getState().switchToSequence('seq-1')
    const seqDoc = buildVideoPreviewDocument()
    expect((seqDoc as { schemaVersion?: unknown } | null)?.schemaVersion).toBe('2.1')
    expect(seqDoc?.timeline.items.map((i) => i.id)).toEqual(['seq-item-1'])
    expect(seqDoc?.metadata).toMatchObject({
      width: 1280,
      height: 720,
      fps: 24,
    })
  })
})

describe('createPreviewOpenSession (Bug 2 open/patch races & empty timeline)', () => {
  beforeEach(() => {
    resetStores()
    vi.useFakeTimers()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('opens empty timelines, defers openedRef until resolve, gates patches during in-flight open, and retries failed opens', async () => {
    let items: TimelineItem[] = []
    const makeDoc = (): CanonicalProjectDoc =>
      ({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: { tracks: [{ id: 't1' }], items, transitions: [], keyframes: [], compositions: [] },
      }) as unknown as CanonicalProjectDoc

    const snapshots: number[] = []
    const patches: number[] = []
    type OpenResult = StreamInfo & { generation: number }
    let resolveFirstOpen!: (info: OpenResult) => void
    let rejectRetryOpen!: (err: Error) => void
    let resolveThirdOpen!: (info: OpenResult) => void

    let openCall = 0
    const openEngine = vi.fn(() => {
      openCall += 1
      if (openCall === 1) {
        return new Promise<OpenResult>((resolve) => {
          resolveFirstOpen = resolve
        })
      }
      if (openCall === 2) {
        return new Promise<OpenResult>((_resolve, reject) => {
          rejectRetryOpen = reject
        })
      }
      return new Promise<OpenResult>((resolve) => {
        resolveThirdOpen = resolve
      })
    })

    const host = {
      playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
      document: {
        snapshot: vi.fn((_text: string, rev: number) => snapshots.push(rev)),
        patch: vi.fn((_text: string, rev: number) => patches.push(rev)),
      },
    } as unknown as HostBridge

    const box1: PreviewBox = {
      width: 640,
      height: 360,
      scale: 1,
      projectWidth: 1920,
      projectHeight: 1080,
      projectFps: 30,
      quality: 1,
    }
    const openedRef: { current: OpenedPreviewState | null } = { current: null }
    const openInFlightRef: { current: Promise<void> | null } = { current: null }
    const streams: number[] = []
    const redraws: number[] = []

    const session1 = createPreviewOpenSession({
      host,
      box: box1,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument: makeDoc,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => undefined,
      getStreamInfoOnOpen: (info) => streams.push(info.generation),
      onRedraw: () => redraws.push(1),
      log: vi.fn(),
      record: vi.fn(),
    })

    session1.push()
    expect(openEngine).toHaveBeenCalledTimes(1)
    expect(openedRef.current).toBeNull()

    items = [makeShapeItem('v1', 't1', 0, 30)]
    session1.push()
    expect(openEngine).toHaveBeenCalledTimes(1)
    expect(patches).toEqual([])
    expect(snapshots).toEqual([])

    resolveFirstOpen({
      frames: 1,
      width: 640,
      height: 360,
      rate: { num: 30, den: 1 },
      preroll: 2,
      generation: 1,
    })
    await vi.advanceTimersByTimeAsync(0)
    expect(openedRef.current).toEqual({ host, box: box1 })
    expect(streams).toEqual([1])
    expect(patches).toEqual([2])

    session1.dispose()
    const box2: PreviewBox = { ...box1, quality: 0.5 }
    const session2 = createPreviewOpenSession({
      host,
      box: box2,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument: makeDoc,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => undefined,
      getStreamInfoOnOpen: (info) => streams.push(info.generation),
      onRedraw: () => redraws.push(1),
      log: vi.fn(),
      record: vi.fn(),
    })

    session2.push()
    expect(openEngine).toHaveBeenCalledTimes(2)
    rejectRetryOpen(new Error('transient open error'))
    await vi.advanceTimersByTimeAsync(0)
    expect(openedRef.current).toBeNull()

    await vi.advanceTimersByTimeAsync(20)
    expect(openEngine).toHaveBeenCalledTimes(3)
    resolveThirdOpen({
      frames: 30,
      width: 320,
      height: 180,
      rate: { num: 30, den: 1 },
      preroll: 2,
      generation: 2,
    })
    await vi.advanceTimersByTimeAsync(0)
    expect(openedRef.current).toEqual({ host, box: box2 })
    expect(streams).toEqual([1, 2])
    session2.dispose()
  })

  it('sends transient document.patch only during interactive drag and clears via clearPreviewPatch without touching EngineSession journal', async () => {
    useSessionStore.getState().resetSession()
    useSessionStore.setState({ sessionOpen: true, revision: 3, activeJournalPath: '/tmp/ws/projects/p1/session.journal.ndjson' })

    let x = 10
    let dragging = false
    const makeDoc = (): CanonicalProjectDoc =>
      ({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1' }],
          items: [{ id: 'clip-1', trackId: 't1', from: 0, durationInFrames: 30, type: 'shape', transform: { x } }],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      }) as unknown as CanonicalProjectDoc

    const clearPreviewPatch = vi.fn()
    const patch = vi.fn()
    const snapshot = vi.fn()
    const openEngine = vi.fn(async () => ({
      frames: 30,
      width: 640,
      height: 360,
      rate: { num: 30, den: 1 },
      preroll: 2,
      generation: 1,
    }))
    const host = {
      playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
      document: { snapshot, patch, clearPreviewPatch },
      session: {
        applyCommand: vi.fn(),
        undo: vi.fn(),
        redo: vi.fn(),
        revision: vi.fn(),
        projectJson: vi.fn(),
        saveProject: vi.fn(),
        openWithJournal: vi.fn(),
        checkJournal: vi.fn(),
        recoverJournal: vi.fn(),
        discardJournal: vi.fn(),
        onDelta: () => () => {},
      },
    } as unknown as HostBridge

    const box: PreviewBox = {
      width: 640,
      height: 360,
      scale: 1,
      projectWidth: 1920,
      projectHeight: 1080,
      projectFps: 30,
      quality: 1,
      compositionId: 'comp-9',
    }
    const openedRef: { current: OpenedPreviewState | null } = { current: null }
    const openInFlightRef: { current: Promise<void> | null } = { current: null }

    const vpSession = createPreviewOpenSession({
      host,
      box,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument: makeDoc,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => (dragging ? 'clip-1' : undefined),
      isInteractiveDrag: () => dragging,
      getStreamInfoOnOpen: vi.fn(),
      onRedraw: vi.fn(),
      log: vi.fn(),
      record: vi.fn(),
    })

    vpSession.push()
    await vi.advanceTimersByTimeAsync(0)
    // Open passes undefined journalPath and forwards compositionId
    expect(openEngine).toHaveBeenCalledWith(
      expect.any(String),
      1,
      640,
      360,
      1,
      1,
      {},
      undefined,
      'comp-9',
      undefined,
    )

    // Non-drag timeline edits while sessionOpen === true do not emit snapshot or patch
    x = 25
    vpSession.push()
    expect(snapshot).not.toHaveBeenCalled()
    expect(patch).not.toHaveBeenCalled()

    // Interactive drag emits transient preview patch, then clearPreviewPatch when drag ends
    dragging = true
    x = 90
    vpSession.push()
    expect(patch).toHaveBeenCalledTimes(1)

    dragging = false
    x = 25
    vpSession.push()
    expect(clearPreviewPatch).toHaveBeenCalledWith('comp-9')
    vpSession.dispose()
  })

  it('routes interactive drags through typed document.previewCommand without calling buildDocument or document.patch', async () => {
    useSessionStore.getState().resetSession()
    useSessionStore.setState({ sessionOpen: true, revision: 3, activeJournalPath: '/tmp/ws/projects/p1/session.journal.ndjson' })

    let dragging = false
    let dragX = 50
    const buildDocument = vi.fn(
      () =>
        ({
          schemaVersion: '2.1',
          metadata: { width: 1920, height: 1080, fps: 30 },
          timeline: {
            tracks: [{ id: 't1' }],
            items: [{ id: 'clip-1', trackId: 't1', from: 0, durationInFrames: 30, type: 'shape', transform: { x: 10 } }],
            transitions: [],
            keyframes: [],
            compositions: [],
          },
        }) as unknown as CanonicalProjectDoc,
    )
    const previewCommand = vi.fn()
    const clearPreviewPatch = vi.fn()
    const patch = vi.fn()
    const snapshot = vi.fn()
    const onPreviewCommand = vi.fn()
    const openEngine = vi.fn(async () => ({
      frames: 30,
      width: 640,
      height: 360,
      rate: { num: 30, den: 1 },
      preroll: 2,
      generation: 1,
    }))
    const host = {
      playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
      document: { snapshot, patch, previewCommand, clearPreviewPatch },
      session: {
        applyCommand: vi.fn(),
        undo: vi.fn(),
        redo: vi.fn(),
        revision: vi.fn(),
        projectJson: vi.fn(),
        saveProject: vi.fn(),
        openWithJournal: vi.fn(),
        checkJournal: vi.fn(),
        recoverJournal: vi.fn(),
        discardJournal: vi.fn(),
        onDelta: () => () => {},
      },
    } as unknown as HostBridge

    const box: PreviewBox = {
      width: 640,
      height: 360,
      scale: 1,
      projectWidth: 1920,
      projectHeight: 1080,
      projectFps: 30,
      quality: 1,
      compositionId: 'comp-9',
    }
    const openedRef: { current: OpenedPreviewState | null } = { current: null }
    const openInFlightRef: { current: Promise<void> | null } = { current: null }

    const vpSession = createPreviewOpenSession({
      host,
      box,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument,
      buildPreviewCommand: () =>
        dragging
          ? {
              command: {
                op: 'patchItems',
                composition_id: 'comp-9',
                patches_json: JSON.stringify([{ id: 'clip-1', livePreview: { transform: { x: dragX } } }]),
                repair_transitions: false,
              },
              draggedAt: { id: 'clip-1', x: dragX, y: 0 },
            }
          : null,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => (dragging ? 'clip-1' : undefined),
      isInteractiveDrag: () => dragging,
      getStreamInfoOnOpen: vi.fn(),
      onRedraw: vi.fn(),
      onPreviewCommand,
      log: vi.fn(),
      record: vi.fn(),
    })

    vpSession.push()
    await vi.advanceTimersByTimeAsync(0)
    buildDocument.mockClear()

    dragging = true
    dragX = 120
    vpSession.push()
    dragX = 180
    vpSession.push()
    // Duplicate drag coordinates are deduplicated without extra IPC
    vpSession.push()

    expect(buildDocument).not.toHaveBeenCalled()
    expect(patch).not.toHaveBeenCalled()
    expect(previewCommand).toHaveBeenCalledTimes(2)
    expect(onPreviewCommand).toHaveBeenCalledTimes(2)
    expect(vpSession.getDraggedAt()).toEqual({ id: 'clip-1', x: 180, y: 0 })

    dragging = false
    vpSession.push()
    expect(clearPreviewPatch).toHaveBeenCalledWith('comp-9')
    expect(buildDocument).not.toHaveBeenCalled()
    vpSession.dispose()
  })

  it('refreshes lastSyncedDoc from lastCommittedDoc after previewCommand drag commit so a subsequent transaction drag back to the pre-gizmo value is not dropped', async () => {
    const makeDocAt = (x: number): CanonicalProjectDoc =>
      ({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1' }],
          items: [{ id: 'clip-1', trackId: 't1', from: 0, durationInFrames: 30, type: 'shape', transform: { x } }],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      }) as unknown as CanonicalProjectDoc

    const initialDoc = makeDocAt(10)
    const postGizmoDoc = makeDocAt(200)
    let currentX = 10
    let gizmoDragging = false

    useSessionStore.getState().resetSession()
    useSessionStore.setState({
      sessionOpen: true,
      revision: 3,
      lastCommittedDoc: initialDoc,
      hasPendingBridgeTasks: false,
      transactionDepth: 0,
    })

    const previewCommand = vi.fn()
    const clearPreviewPatch = vi.fn()
    const patch = vi.fn()
    const snapshot = vi.fn()
    const openEngine = vi.fn(async () => ({
      frames: 30,
      width: 640,
      height: 360,
      rate: { num: 30, den: 1 },
      preroll: 2,
      generation: 1,
    }))
    const host = {
      playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
      document: { snapshot, patch, previewCommand, clearPreviewPatch },
      session: {
        applyCommand: vi.fn(),
        undo: vi.fn(),
        redo: vi.fn(),
        revision: vi.fn(),
        projectJson: vi.fn(),
        saveProject: vi.fn(),
        openWithJournal: vi.fn(),
        checkJournal: vi.fn(),
        recoverJournal: vi.fn(),
        discardJournal: vi.fn(),
        onDelta: () => () => {},
      },
    } as unknown as HostBridge

    const box: PreviewBox = {
      width: 640,
      height: 360,
      scale: 1,
      projectWidth: 1920,
      projectHeight: 1080,
      projectFps: 30,
      quality: 1,
    }
    const openedRef: { current: OpenedPreviewState | null } = { current: null }
    const openInFlightRef: { current: Promise<void> | null } = { current: null }

    const vpSession = createPreviewOpenSession({
      host,
      box,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument: () => makeDocAt(currentX),
      buildPreviewCommand: () =>
        gizmoDragging
          ? {
              command: {
                op: 'patchItems',
                composition_id: null,
                patches_json: JSON.stringify([{ id: 'clip-1', livePreview: { transform: { x: 200 } } }]),
                repair_transitions: false,
              },
              draggedAt: { id: 'clip-1', x: 200, y: 0 },
            }
          : null,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => (gizmoDragging ? 'clip-1' : undefined),
      isInteractiveDrag: () => gizmoDragging,
      getStreamInfoOnOpen: vi.fn(),
      onRedraw: vi.fn(),
      log: vi.fn(),
      record: vi.fn(),
    })

    // 1. Initial open at x = 10
    vpSession.push()
    await vi.advanceTimersByTimeAsync(0)
    expect(patch).not.toHaveBeenCalled()

    // 2. Gizmo previewCommand drag to x = 200
    gizmoDragging = true
    vpSession.push()
    expect(previewCommand).toHaveBeenCalledTimes(1)

    // 3. Gizmo drag commits x = 200 to Rust session and clears preview patch
    gizmoDragging = false
    currentX = 200
    useSessionStore.setState({ lastCommittedDoc: postGizmoDoc, hasPendingBridgeTasks: false })
    vpSession.push()
    expect(clearPreviewPatch).toHaveBeenCalledTimes(1)

    // 4. Properties slider transaction drag back to the pre-gizmo value (x = 10)
    useSessionStore.setState({ transactionDepth: 1 })
    currentX = 10
    vpSession.push()

    expect(patch).toHaveBeenCalledTimes(1)
    const sentPatch = JSON.parse(patch.mock.calls[0]![0] as string) as {
      ops: Array<{ op: string; in?: string; value?: { id?: string; transform?: { x?: number } } }>
    }
    expect(sentPatch.ops).toHaveLength(1)
    expect(sentPatch.ops[0]?.op).toBe('upsert')
    expect(sentPatch.ops[0]?.value?.transform?.x).toBe(10)

    useSessionStore.setState({ transactionDepth: 0 })
    vpSession.dispose()
  })

  it('buildLivePreviewCommand merges preview.properties.crop over source.crop for corner-pin reference size', () => {
    const project: Project = {
      id: 'proj-pin-crop',
      name: 'Pin Crop',
      description: '',
      duration: 0,
      createdAt: 1,
      updatedAt: 1,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    }
    useProjectStore.getState().setCurrentProject(project)
    const track = makeTrack('t-v1')
    const item = {
      id: 'img-1',
      type: 'image',
      trackId: 't-v1',
      from: 0,
      durationInFrames: 60,
      label: 'img-1',
      src: '/tmp/a.png',
      mediaId: 'm1',
      sourceWidth: 1000,
      sourceHeight: 500,
      transform: { x: 0, y: 0, width: 1000, height: 1000, rotation: 0, opacity: 1 },
      crop: { left: 0, right: 0, top: 0, bottom: 0 },
    } as unknown as TimelineItem
    useItemsStore.getState().setTracks([track])
    useItemsStore.getState().setItems([item])

    useGizmoStore.setState({
      activeGizmo: null,
      previewTransform: null,
      preview: {
        'img-1': {
          properties: { crop: { left: 0.25, right: 0.25, top: 0, bottom: 0, refit: true } },
        },
      },
    })
    useCornerPinStore.setState({
      editingItemId: 'img-1',
      previewCornerPin: {
        topLeft: [0, 0],
        topRight: [0, 0],
        bottomRight: [0, 0],
        bottomLeft: [0, 0],
      },
    })

    const built = buildLivePreviewCommand(null)
    const fullDoc = buildVideoPreviewDocument()
    expect(built).not.toBeNull()
    expect(fullDoc).not.toBeNull()
    const docItem = (
      fullDoc!.timeline.items as Array<{
        id: string
        cornerPin?: { referenceWidth?: number; referenceHeight?: number }
      }>
    ).find((entry) => entry.id === 'img-1')
    expect(built!.command.op).toBe('patchItems')
    if (built!.command.op === 'patchItems') {
      const patches = JSON.parse(built!.command.patches_json) as Array<{
        id: string
        cornerPin?: { referenceWidth?: number; referenceHeight?: number }
      }>
      // With refit crop (500x500 cropped area fitted into 1000x1000 container -> 2x scale),
      // reference size is 2000x1000 (not 1000x500 from source.crop) and matches buildVideoPreviewDocument().
      expect(patches[0]?.cornerPin?.referenceWidth).toBe(2000)
      expect(patches[0]?.cornerPin?.referenceHeight).toBe(1000)
      expect(patches[0]?.cornerPin).toEqual(docItem?.cornerPin)
    }

    useCornerPinStore.setState({ editingItemId: null, previewCornerPin: null })
  })
})

describe('createPreviewTransportController & resolveVideoPreviewSeekFrame (Bugs 2 & 3)', () => {
  beforeEach(() => {
    resetStores()
  })

  it('tracks live totalFramesRef without restarting Play and seeks past initial stream.frames', () => {
    const play = vi.fn()
    const stop = vi.fn()
    const seek = vi.fn()
    const setPlayingSync = vi.fn()
    const totalFramesRef = { current: 50 }
    const effectiveFpsRef = { current: 30 }

    const controller = createPreviewTransportController({
      playback: { play, stop, seek },
      streamRate: { num: 30, den: 1 },
      totalFramesRef,
      effectiveFpsRef,
      setPlayingSync,
    })

    const cleanup = controller.init()
    expect(seek).toHaveBeenCalledWith(0)

    usePlaybackStore.getState().play()
    expect(play).toHaveBeenCalledTimes(1)
    expect(setPlayingSync).toHaveBeenLastCalledWith(true)

    totalFramesRef.current = 400
    expect(play).toHaveBeenCalledTimes(1)

    usePlaybackStore.getState().setCurrentFrame(250)
    usePlaybackStore.getState().pause()
    expect(setPlayingSync).toHaveBeenLastCalledWith(false)
    expect(stop).toHaveBeenCalledTimes(1)
    expect(seek).toHaveBeenLastCalledWith(250)

    cleanup()
  })

  it('stops forward playback on reverse shuttle (J) and steps backward to 0 via rAF seek()', () => {
    const play = vi.fn()
    const stop = vi.fn()
    const seek = vi.fn()
    const setPlayingSync = vi.fn()
    const totalFramesRef = { current: 100 }
    const effectiveFpsRef = { current: 30 }
    const rafQueue: Array<(time: number) => void> = []

    const controller = createPreviewTransportController({
      playback: { play, stop, seek },
      streamRate: { num: 30, den: 1 },
      totalFramesRef,
      effectiveFpsRef,
      setPlayingSync,
      requestFrame: (cb) => {
        rafQueue.push(cb)
        return rafQueue.length
      },
      cancelFrame: vi.fn(),
    })

    const cleanup = controller.init()
    usePlaybackStore.getState().setCurrentFrame(20)
    usePlaybackStore.getState().play()
    expect(play).toHaveBeenCalledTimes(1)

    usePlaybackStore.getState().shuttleReverse()
    expect(setPlayingSync).toHaveBeenLastCalledWith(false)
    expect(stop).toHaveBeenCalledTimes(1)
    expect(rafQueue).toHaveLength(1)

    rafQueue.shift()!(1000)
    rafQueue.shift()!(1100)
    expect(usePlaybackStore.getState().currentFrame).toBe(17)
    expect(seek).toHaveBeenLastCalledWith(17)
    expect(usePlaybackStore.getState().isPlaying).toBe(true)

    let t = 1100
    while (rafQueue.length > 0 && t < 3000) {
      t += 100
      rafQueue.shift()!(t)
    }
    expect(usePlaybackStore.getState().currentFrame).toBe(0)
    expect(usePlaybackStore.getState().isPlaying).toBe(false)
    expect(seek).toHaveBeenLastCalledWith(0)

    cleanup()
  })

  describe('native reverse shuttle', () => {
    const makeController = (totalFrames = 100) => {
      const bridge = { play: vi.fn(), stop: vi.fn(), seek: vi.fn(), playReverse: vi.fn() }
      const requestFrame = vi.fn(() => 1)
      const setPlayingSync = vi.fn()
      const controller = createPreviewTransportController({
        playback: bridge,
        streamRate: { num: 30, den: 1 },
        totalFramesRef: { current: totalFrames },
        effectiveFpsRef: { current: 30 },
        setPlayingSync,
        requestFrame,
        cancelFrame: vi.fn(),
      })
      return { bridge, requestFrame, setPlayingSync, controller, cleanup: controller.init() }
    }

    it('plays J on the engine instead of the rAF loop, follows presented frames down, and pauses at frame 0', () => {
      const { bridge, requestFrame, setPlayingSync, controller, cleanup } = makeController()
      usePlaybackStore.getState().setCurrentFrame(20)
      usePlaybackStore.getState().play()
      expect(bridge.play).toHaveBeenCalledTimes(1)

      usePlaybackStore.getState().shuttleReverse()
      expect(bridge.playReverse.mock.calls).toEqual([[20, 1]])
      expect(setPlayingSync).toHaveBeenLastCalledWith(false)
      expect(bridge.stop).not.toHaveBeenCalled()
      expect(requestFrame).not.toHaveBeenCalled()

      controller.notePresented(19)
      expect(usePlaybackStore.getState().currentFrame).toBe(19)
      controller.notePresented(24)
      expect(usePlaybackStore.getState().currentFrame).toBe(19)
      expect(usePlaybackStore.getState().isPlaying).toBe(true)

      controller.notePresented(0)
      expect(usePlaybackStore.getState().currentFrame).toBe(0)
      expect(usePlaybackStore.getState().isPlaying).toBe(false)
      expect(bridge.stop).toHaveBeenCalledTimes(1)
      expect(bridge.seek).toHaveBeenLastCalledWith(0)
      cleanup()
    })

    it('re-issues from the last presented frame on a rate change, and L cancels it for forward play', () => {
      const { bridge, controller, cleanup } = makeController()
      usePlaybackStore.getState().setCurrentFrame(60)
      usePlaybackStore.getState().shuttleReverse()
      controller.notePresented(55)
      usePlaybackStore.getState().shuttleReverse()
      controller.notePresented(50)
      usePlaybackStore.getState().shuttleReverse()
      expect(bridge.playReverse.mock.calls).toEqual([
        [60, 1],
        [55, 2],
        [50, 4],
      ])

      usePlaybackStore.getState().shuttleForward()
      expect(bridge.play).toHaveBeenLastCalledWith(50, { end: 100 })
      controller.notePresented(40)
      expect(usePlaybackStore.getState().currentFrame).toBe(50)
      expect(bridge.playReverse).toHaveBeenCalledTimes(3)
      cleanup()
    })

    it('stops the engine on K and holds the last presented frame', () => {
      const { bridge, controller, cleanup } = makeController()
      usePlaybackStore.getState().setCurrentFrame(30)
      usePlaybackStore.getState().shuttleReverse()
      controller.notePresented(28)
      bridge.seek.mockClear()

      usePlaybackStore.getState().pause()
      expect(bridge.stop).toHaveBeenCalledTimes(1)
      expect(bridge.seek.mock.calls).toEqual([[28]])
      controller.notePresented(27)
      expect(usePlaybackStore.getState().currentFrame).toBe(28)
      cleanup()
    })

    it('keeps the rAF loop for speeds the engine does not reverse at', () => {
      const { bridge, requestFrame, cleanup } = makeController()
      usePlaybackStore.getState().setCurrentFrame(20)
      usePlaybackStore.getState().play()
      usePlaybackStore.getState().setPlaybackRate(-8)
      expect(bridge.playReverse).not.toHaveBeenCalled()
      expect(bridge.stop).toHaveBeenCalledTimes(1)
      expect(requestFrame).toHaveBeenCalledTimes(1)
      cleanup()
    })

    it('starts from the last frame when the playhead is past the end, and pauses at once from frame 0', () => {
      const { bridge, cleanup } = makeController(50)
      usePlaybackStore.getState().setCurrentFrame(80)
      usePlaybackStore.getState().shuttleReverse()
      expect(bridge.playReverse.mock.calls).toEqual([[49, 1]])
      usePlaybackStore.getState().pause()

      usePlaybackStore.getState().setCurrentFrame(0)
      usePlaybackStore.getState().shuttleReverse()
      expect(bridge.playReverse).toHaveBeenCalledTimes(1)
      expect(usePlaybackStore.getState().isPlaying).toBe(false)
      expect(bridge.seek).toHaveBeenLastCalledWith(0)
      cleanup()
    })
  })

  it('respects previewFrameEpoch >= currentFrameEpoch when resolving seek frame', () => {
    usePlaybackStore.getState().setCurrentFrame(10)
    usePlaybackStore.getState().setPreviewFrame(40)
    expect(resolveVideoPreviewSeekFrame(usePlaybackStore.getState())).toBe(40)

    usePlaybackStore.getState().setCurrentFrame(15)
    expect(resolveVideoPreviewSeekFrame(usePlaybackStore.getState())).toBe(15)
  })

  it('preserves aspectRatioLocked=false in livePreview.transform during non-uniform gizmo edge drag', () => {
    const project: Project = {
      id: 'proj-gizmo',
      name: 'Gizmo Drag',
      description: '',
      duration: 0,
      createdAt: 1,
      updatedAt: 1,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    }
    useProjectStore.getState().setCurrentProject(project)
    const track = makeTrack('t-v1')
    const item = {
      ...makeShapeItem('clip-1', 't-v1', 0, 60),
      transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
    } as TimelineItem
    useItemsStore.getState().setTracks([track])
    useItemsStore.getState().setItems([item])

    useGizmoStore.setState({
      activeGizmo: {
        interactionId: 1,
        itemId: 'clip-1',
        mode: 'scale',
        activeHandle: 'e',
        startPoint: { x: 0, y: 0 },
        currentPoint: { x: 320, y: 0 },
        startTransform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
        shiftKey: false,
        altKey: false,
        ctrlKey: false,
        aspectRatioLocked: false,
      },
      previewTransform: {
        x: 160,
        y: 0,
        width: 960,
        height: 360,
        rotation: 0,
        opacity: 1,
        aspectRatioLocked: false,
      },
      preview: null,
    })

    const doc = buildVideoPreviewDocument()
    expect(doc).not.toBeNull()
    const items = (doc!.timeline as { items: Array<{ id: string; livePreview?: { transform?: { width?: number; height?: number; aspectRatioLocked?: boolean } } }> }).items
    const built = items.find((entry) => entry.id === 'clip-1')
    expect(built?.livePreview?.transform).toMatchObject({
      width: 960,
      height: 360,
      aspectRatioLocked: false,
    })
  })
})

describe('RAM preview proxy-progress stability and full-project wrap-around', () => {
  const prevWindow = globalThis.window

  beforeEach(() => {
    resetStores()
    usePreviewCacheStore.getState().reset()
    useMediaLibraryStore.setState({ proxyStatus: new Map(), proxyProgress: new Map() })
  })

  afterEach(() => {
    if (prevWindow === undefined) {
      delete (globalThis as { window?: unknown }).window
    } else {
      ;(globalThis as { window?: unknown }).window = prevWindow
    }
  })

  it('setProxyStatus keeps exact proxyStatus Map reference when status is unchanged', () => {
    const store = useMediaLibraryStore.getState()
    store.setProxyStatus('clip-1', 'generating')
    const firstMap = useMediaLibraryStore.getState().proxyStatus
    store.setProxyStatus('clip-1', 'generating')
    expect(useMediaLibraryStore.getState().proxyStatus).toBe(firstMap)

    store.setProxyStatus('clip-1', 'ready')
    expect(useMediaLibraryStore.getState().proxyStatus).not.toBe(firstMap)
    expect(useMediaLibraryStore.getState().proxyStatus.get('clip-1')).toBe('ready')
  })

  it('tracks pendingWrapEnd, preserves lastOriginFrame on wrap, and clears pendingWrapEnd on cancel', async () => {
    const ramPreview = vi.fn(async () => 42)
    const stop = vi.fn()
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        engine: { ramPreview },
        playback: { stop },
      },
    }

    const req1 = await startRamPreviewSession(457, 2343, { wrapBeforeOrigin: true })
    expect(req1).toBe(42)
    expect(ramPreview).toHaveBeenCalledWith(457, 2343)
    expect(usePreviewCacheStore.getState().lastOriginFrame).toBe(457)
    expect(usePreviewCacheStore.getState().pendingWrapEnd).toBe(457)

    const req2 = await startRamPreviewSession(0, 457, { preserveOrigin: true })
    expect(req2).toBe(42)
    expect(ramPreview).toHaveBeenCalledWith(0, 457)
    expect(usePreviewCacheStore.getState().lastOriginFrame).toBe(457)
    expect(usePreviewCacheStore.getState().pendingWrapEnd).toBeNull()

    await startRamPreviewSession(120, 600, { wrapBeforeOrigin: true })
    expect(usePreviewCacheStore.getState().pendingWrapEnd).toBe(120)
    cancelRamPreviewSession()
    expect(stop).toHaveBeenCalledTimes(1)
    expect(usePreviewCacheStore.getState().pendingWrapEnd).toBeNull()
  })
})

describe('createPreviewOpenSession canvas resize race protection', () => {
  beforeEach(() => {
    resetStores()
    vi.useFakeTimers()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('defers openEngine while session bridge tasks are pending and retries when open.ok project dimensions mismatch box', async () => {
    useSessionStore.getState().resetSession()
    useSessionStore.setState({ sessionOpen: true, hasPendingBridgeTasks: true })

    const makeDoc = (): CanonicalProjectDoc =>
      ({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: { tracks: [{ id: 't1' }], items: [], transitions: [], keyframes: [], compositions: [] },
      }) as unknown as CanonicalProjectDoc

    let openCount = 0
    const openEngine = vi.fn(async () => {
      openCount += 1
      return {
        frames: 30,
        width: 640,
        height: 360,
        projectWidth: openCount === 1 ? 1080 : 1920,
        projectHeight: openCount === 1 ? 1920 : 1080,
        rate: { num: 30, den: 1 },
        preroll: 2,
        generation: openCount,
      }
    })
    const host = {
      playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
      document: { snapshot: vi.fn(), patch: vi.fn(), clearPreviewPatch: vi.fn() },
      session: {
        applyCommand: vi.fn(),
        undo: vi.fn(),
        redo: vi.fn(),
        revision: vi.fn(),
        projectJson: vi.fn(),
        saveProject: vi.fn(),
        openWithJournal: vi.fn(),
        checkJournal: vi.fn(),
        recoverJournal: vi.fn(),
        discardJournal: vi.fn(),
        onDelta: () => () => {},
      },
    } as unknown as HostBridge

    const box: PreviewBox = {
      width: 640,
      height: 360,
      scale: 1,
      projectWidth: 1920,
      projectHeight: 1080,
      projectFps: 30,
      quality: 1,
    }
    const openedRef: { current: OpenedPreviewState | null } = { current: null }
    const openInFlightRef: { current: Promise<void> | null } = { current: null }
    const streams: number[] = []

    const session = createPreviewOpenSession({
      host,
      box,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument: makeDoc,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => undefined,
      getStreamInfoOnOpen: (info) => streams.push(info.generation),
      onRedraw: vi.fn(),
      log: vi.fn(),
      record: vi.fn(),
    })

    session.push()
    expect(openEngine).toHaveBeenCalledTimes(0)
    expect(openedRef.current).toBeNull()

    useSessionStore.setState({ hasPendingBridgeTasks: false })
    session.push()
    expect(openEngine).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(0)
    expect(openedRef.current).toBeNull()
    expect(streams).toEqual([])

    await vi.advanceTimersByTimeAsync(20)
    expect(openEngine).toHaveBeenCalledTimes(2)
    expect(openedRef.current).toEqual({ host, box })
    expect(streams).toEqual([2])
    session.dispose()
  })

  it('clamps redraw, seek, and play to live store duration before React re-renders totalFramesRef', () => {
    resetStores()
    const track = makeTrack('t-shrink')
    useItemsStore.getState().setTracks([track])
    useItemsStore.getState().setItems([makeShapeItem('s1', 't-shrink', 0, 1643)])
    usePlaybackStore.getState().setCurrentFrame(1092)

    const seeks: number[] = []
    const plays: Array<{ from: number; end?: number }> = []
    const playback = {
      seek: (n: number) => seeks.push(n),
      play: (from: number, opts?: { end?: number }) => plays.push({ from, end: opts?.end }),
      stop: vi.fn(),
    } as unknown as HostBridge['playback']

    const staleTotalFramesRef = { current: 1643 }
    const controller = createPreviewTransportController({
      playback,
      streamRate: { num: 60000, den: 1001 },
      totalFramesRef: staleTotalFramesRef,
      effectiveFpsRef: { current: 59.94 },
      setPlayingSync: vi.fn(),
    })

    useItemsStore.getState().setItems([makeShapeItem('s1', 't-shrink', 0, 813)])
    controller.redraw()
    expect(seeks).toEqual([812])

    useItemsStore.getState().setItems([makeShapeItem('s1', 't-shrink', 0, 408)])
    controller.seek(812)
    expect(seeks).toEqual([812, 407])

    controller.start(812, 1)
    expect(plays).toEqual([{ from: 407, end: 408 }])
    controller.dispose()
  })
})
