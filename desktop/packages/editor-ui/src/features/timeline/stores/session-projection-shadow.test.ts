import { beforeEach, describe, expect, it } from 'vitest'
import type { ShadowPendingClean, ShadowPiece } from '@/types/extensions-data'
import type { Project } from '@/types/project'
import type { VideoItem } from '@/types/timeline'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { createMarkersApi } from '@/studio/sdk/namespaces/markers'
import { syncInactiveTranscriptCaptions } from '@/features/media-library/deps/timeline-stores'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import { renameCompoundClip } from './actions/composition-lifecycle-actions'
import { setVectorDimensionsSeparated } from './actions/keyframe-actions'
import {
  clearInPoint,
  clearOutPoint,
  setInOutPoints,
  setInOutPointsWithoutHistory,
} from './actions/marker-actions'
import { setTracks } from './actions/track-actions'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore } from './compositions-store'
import { useItemsStore } from './items-store'
import { useKeyframesStore } from './keyframes-store'
import { useMarkersStore } from './markers-store'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  recordShadowPendingDrop,
  recordShadowPendingKeep,
  recordShadowPieceSource,
  resetRuntimeMediaOverlay,
} from './session-projection'
import { useSessionStore } from './session-store'
import { buildTimelineFromStores, hydrateTimelineStoresFromProject } from './timeline-persistence'
import { useTimelineSettingsStore } from './timeline-settings-store'

const MARK = { x: 400, y: 300, sourceFrame: 10, radius: 40 }

function makePending(overrides: Partial<ShadowPendingClean> = {}): ShadowPendingClean {
  return {
    attemptId: 'att-1',
    uploadId: 'up-1',
    startFrame: 0,
    frames: 60,
    ranges: [{ startFrame: 0, endFrame: 30 }],
    passJobId: 'track-1',
    credits: 10,
    segments: [
      {
        startSeconds: 0,
        endSeconds: 1,
        anchor: { timeSeconds: 10 / 30, x: 400, y: 300, radius: 40 },
        trackJobIds: ['track-1'],
      },
    ],
    startedAt: '2026-12-14T10:00:00.000Z',
    ...overrides,
  }
}

function makeClip(overrides: Partial<VideoItem> = {}): VideoItem {
  return makeTimelineVideoItem({
    id: 'clip-1',
    trackId: 't1',
    from: 0,
    durationInFrames: 60,
    mediaId: 'm1',
    label: 'clip.mp4',
    src: 'editor-media:///clip.mp4',
    shadowRemoval: {
      mark: MARK,
      ranges: [],
      pieces: [],
    },
    ...overrides,
  })
}

function makeDocJson(items: VideoItem[], projectId = 'proj-shadow', compositions?: unknown[]): string {
  return JSON.stringify({
    schemaVersion: '2.1',
    revision: 2,
    id: projectId,
    name: 'Shadow Projection',
    metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    timeline: {
      tracks: [{ id: 't1', order: 0, visible: true }],
      items,
      transitions: [],
      keyframes: [],
      ...(compositions ? { compositions } : {}),
    },
  })
}

describe('shadowRemoval runtime metadata across session projection', () => {
  beforeEach(() => {
    resetRuntimeMediaOverlay()
    useSessionStore.getState().resetSession()
    useCompositionNavigationStore.getState().resetToRoot()
    useCompositionsStore.getState().setCompositions([])
    useTimelineSettingsStore.setState({ fps: 30, isTimelineLoading: false })
    useProjectStore.getState().setCurrentProject({
      id: 'proj-shadow',
      name: 'Shadow Projection',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 60,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    })
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([makeClip()])
  })

  it('preserves pending clean across unrelated projections with stale displayMeta and does not copy pending to split halves', () => {
    const staleMeta = captureUiDisplayMeta()
    const pending = makePending({ attemptId: 'att-live' })
    recordShadowPendingKeep('clip-1', pending)
    useItemsStore.getState()._updateItem('clip-1', {
      shadowRemoval: { mark: MARK, ranges: [], pieces: [], pending: [pending] },
    })

    const rustSplitWithoutPending = makeDocJson([
      makeClip({ id: 'clip-1', durationInFrames: 30 }),
      makeClip({ id: 'clip-1-right', from: 30, durationInFrames: 30 }),
    ])
    projectSessionJsonToStores(rustSplitWithoutPending, staleMeta)

    const left = useItemsStore.getState().itemById['clip-1'] as VideoItem
    const right = useItemsStore.getState().itemById['clip-1-right'] as VideoItem
    expect(left.shadowRemoval?.pending).toEqual([pending])
    expect(right.shadowRemoval?.pending).toBeUndefined()
    expect((buildTimelineFromStores().items[0] as VideoItem).shadowRemoval?.pending).toEqual([pending])
  })

  it('prefers fresher UI pending fields over stale Rust pending and blocks resurrection after drop or settled piece', () => {
    const initial = makePending({ attemptId: 'att-1' })
    const updated = makePending({ attemptId: 'att-1', jobId: 'job-1', state: 'unreachable' })
    recordShadowPendingKeep('clip-1', updated)
    useItemsStore.getState()._updateItem('clip-1', {
      shadowRemoval: { mark: MARK, ranges: [], pieces: [], pending: [updated] },
    })

    const rustWithStalePending = makeDocJson([
      makeClip({
        shadowRemoval: { mark: MARK, ranges: [], pieces: [], pending: [initial] },
      }),
    ])
    projectSessionJsonToStores(rustWithStalePending, captureUiDisplayMeta())
    expect((useItemsStore.getState().itemById['clip-1'] as VideoItem).shadowRemoval?.pending).toEqual([
      updated,
    ])

    const staleMetaWithPending = captureUiDisplayMeta()
    recordShadowPendingDrop('clip-1', 'att-1')
    useItemsStore.getState()._updateItem('clip-1', {
      shadowRemoval: { mark: MARK, ranges: [], pieces: [] },
    })
    projectSessionJsonToStores(rustWithStalePending, staleMetaWithPending)
    expect((useItemsStore.getState().itemById['clip-1'] as VideoItem).shadowRemoval?.pending).toBeUndefined()

    const settledPending = makePending({ attemptId: 'att-2', jobId: 'job-settled' })
    const rustSettledPiece: ShadowPiece = {
      jobId: 'job-settled',
      path: 'media/m1/shadow/0_60_att-2.mp4',
      startFrame: 0,
      frames: 60,
    }
    useItemsStore.getState()._updateItem('clip-1', {
      shadowRemoval: { mark: MARK, ranges: [], pieces: [], pending: [settledPending] },
    })
    projectSessionJsonToStores(
      makeDocJson([
        makeClip({
          shadowRemoval: { mark: MARK, ranges: [], pieces: [rustSettledPiece] },
        }),
      ]),
    )
    expect((useItemsStore.getState().itemById['clip-1'] as VideoItem).shadowRemoval?.pending).toBeUndefined()
  })

  it('preserves runtime piece.src matched by path across root and sub-compositions while honoring Rust piece additions and removals', () => {
    const pieceA: ShadowPiece = {
      jobId: 'job-a',
      path: 'media/m1/shadow/0_60_a.mp4',
      startFrame: 0,
      frames: 60,
    }
    const pieceB: ShadowPiece = {
      jobId: 'job-b',
      path: 'media/m1/shadow/60_30_b.mp4',
      startFrame: 60,
      frames: 30,
    }

    useItemsStore.getState().setItems([
      makeClip({
        shadowRemoval: {
          mark: MARK,
          ranges: [],
          pieces: [{ ...pieceA, src: 'editor-media:///hydrated-a.mp4' }],
        },
      }),
    ])
    const meta = captureUiDisplayMeta()
    expect(meta.shadowPieceSrcByPath).toEqual({
      'media/m1/shadow/0_60_a.mp4': 'editor-media:///hydrated-a.mp4',
    })

    recordShadowPieceSource(pieceA.path, 'editor-media:///redownloaded-a.mp4')

    const rustDoc = makeDocJson(
      [
        makeClip({
          shadowRemoval: {
            mark: MARK,
            ranges: [],
            pieces: [{ ...pieceA, src: 'editor-media:///stale-rust.mp4' }, pieceB],
          },
        }),
      ],
      'proj-shadow',
      [
        {
          id: 'comp-1',
          name: 'Comp 1',
          editorKind: 'sequence',
          fps: 30,
          width: 1920,
          height: 1080,
          durationInFrames: 60,
          tracks: [{ id: 'ct1', order: 0, visible: true }],
          items: [
            makeClip({
              id: 'comp-clip-1',
              trackId: 'ct1',
              shadowRemoval: { mark: MARK, ranges: [], pieces: [pieceA] },
            }),
          ],
          transitions: [],
          keyframes: [],
        },
      ],
    )
    projectSessionJsonToStores(rustDoc, meta)

    const rootClip = useItemsStore.getState().itemById['clip-1'] as VideoItem
    expect(rootClip.shadowRemoval?.pieces).toEqual([
      { ...pieceA, src: 'editor-media:///redownloaded-a.mp4' },
      pieceB,
    ])
    const compClip = useCompositionsStore.getState().compositions[0]?.items[0] as VideoItem
    expect(compClip.shadowRemoval?.pieces).toEqual([
      { ...pieceA, src: 'editor-media:///redownloaded-a.mp4' },
    ])

    projectSessionJsonToStores(
      makeDocJson([makeClip({ shadowRemoval: { mark: MARK, ranges: [], pieces: [] } })]),
      captureUiDisplayMeta(),
    )
    expect((useItemsStore.getState().itemById['clip-1'] as VideoItem).shadowRemoval?.pieces).toEqual([])
  })

  it('does not resurrect shadowRemoval when Rust removes it and resets runtime overlays on reload or project switch', async () => {
    const pending = makePending({ attemptId: 'att-discarded' })
    const piecePath = 'media/m1/shadow/0_60_deleted.mp4'
    recordShadowPendingKeep('clip-1', pending)
    recordShadowPieceSource(piecePath, 'editor-media:///deleted-piece.mp4')
    useItemsStore.getState()._updateItem('clip-1', {
      shadowRemoval: { mark: MARK, ranges: [], pieces: [], pending: [pending] },
    })

    const clipWithoutShadow = makeClip()
    delete clipWithoutShadow.shadowRemoval
    projectSessionJsonToStores(makeDocJson([clipWithoutShadow]), captureUiDisplayMeta())
    expect((useItemsStore.getState().itemById['clip-1'] as VideoItem).shadowRemoval).toBeUndefined()

    const reloadedProject = {
      id: 'proj-shadow',
      name: 'Shadow Projection',
      description: '',
      createdAt: 0,
      updatedAt: 1,
      duration: 60,
      revision: 5,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
      timeline: {
        tracks: [{ id: 't1', name: 'V1', kind: 'video', height: 72, locked: false, visible: true, muted: false, solo: false, order: 0 }],
        items: [
          makeClip({
            shadowRemoval: {
              mark: MARK,
              ranges: [],
              pieces: [{ jobId: 'job-del', path: piecePath, startFrame: 0, frames: 60 }],
            },
          }),
        ],
      },
    } as unknown as Project

    await hydrateTimelineStoresFromProject(reloadedProject)
    projectSessionJsonToStores(
      makeDocJson([
        makeClip({
          shadowRemoval: {
            mark: MARK,
            ranges: [],
            pieces: [{ jobId: 'job-del', path: piecePath, startFrame: 0, frames: 60 }],
          },
        }),
      ]),
      captureUiDisplayMeta(),
    )

    const afterReload = useItemsStore.getState().itemById['clip-1'] as VideoItem
    expect(afterReload.shadowRemoval?.pending).toBeUndefined()
    expect(afterReload.shadowRemoval?.pieces[0]?.src).toBeUndefined()
    expect(buildCanonicalProjectSnapshot()?.timeline.items[0]?.shadowRemoval?.pending).toBeUndefined()
  })

  it('projects Rust-authoritative UI metadata directly without requiring displayMeta', () => {
    const richRustDoc = JSON.stringify({
      schemaVersion: '2.1',
      revision: 4,
      id: 'proj-shadow',
      name: 'Rust Authoritative',
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
      timeline: {
        inPoint: 12,
        outPoint: 48,
        autoMark: 'out',
        markers: [{ id: 'mk-1', frame: 24, label: 'Drop', color: '#ff0000' }],
        separatedVectorProperties: { 'clip-1': ['position'] },
        tracks: [
          {
            id: 't1',
            name: 'Hero Video',
            kind: 'video',
            height: 92,
            color: '#22c55e',
            order: 0,
            visible: true,
          },
        ],
        items: [makeClip({ label: 'Rust Label' })],
        transitions: [],
        keyframes: [],
        compositions: [
          {
            id: 'comp-ui',
            name: 'Lower Third',
            editorKind: 'composite-2d',
            fps: 30,
            width: 1920,
            height: 1080,
            durationInFrames: 90,
            inPoint: 4,
            outPoint: 40,
            markers: [{ id: 'cm-1', frame: 10, label: 'Cue', color: '#00ff00' }],
            tracks: [{ id: 'ct1', name: 'Comp V1', kind: 'video', height: 92, order: 0, visible: true }],
            items: [],
            transitions: [],
            keyframes: [],
          },
        ],
      },
    })

    projectSessionJsonToStores(richRustDoc, null)
    expect(useItemsStore.getState().tracks[0]).toMatchObject({
      id: 't1',
      name: 'Hero Video',
      kind: 'video',
      color: '#22c55e',
    })
    expect(useCompositionsStore.getState().compositions[0]).toMatchObject({
      id: 'comp-ui',
      name: 'Lower Third',
      editorKind: 'composite-2d',
      inPoint: 4,
      outPoint: 40,
      markers: [{ id: 'cm-1', frame: 10, label: 'Cue', color: '#00ff00' }],
    })
    expect(useCompositionsStore.getState().compositions[0]?.tracks[0]?.height).toBe(92)
    expect(useItemsStore.getState().itemById['clip-1']?.label).toBe('Rust Label')
    expect(useTimelineSettingsStore.getState().fps).toBe(30)
    const snap = buildCanonicalProjectSnapshot()!
    expect(snap.timeline.inPoint).toBe(12)
    expect(snap.timeline.outPoint).toBe(48)
    expect(snap.timeline.autoMark).toBe('out')
    expect(snap.timeline.markers?.[0]?.label).toBe('Drop')
    expect(snap.timeline.separatedVectorProperties).toEqual({ 'clip-1': ['position'] })
  })

  it('persists compound clip offsets and names, in/out and separated properties across projections and reloads', async () => {
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-1',
        name: 'Comp 1',
        editorKind: 'sequence',
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 90,
        tracks: [makeTimelineTrack({ id: 'ct1', name: 'V1', kind: 'video', order: 0 })],
        items: [],
        transitions: [],
        keyframes: [],
      },
    ])
    useItemsStore.getState().setItems([
      makeClip({ id: 'clip-1', trackId: 't1', from: 0, durationInFrames: 120 }),
      {
        id: 'ci-root',
        type: 'composition',
        sourceFrameOffset: { num: 4, den: 5 },
        trackId: 't1',
        from: 120,
        durationInFrames: 60,
        label: 'Comp 1',
        compositionId: 'comp-1',
        compositionWidth: 1920,
        compositionHeight: 1080,
      },
    ])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'clip-1',
        animationVersion: 2,
        properties: [],
        separatedVectorProperties: ['position'],
      },
    ])
    useMarkersStore.getState().setInOutPoints(10, 60, null)
    installTestSessionBridge()

    expect(renameCompoundClip('comp-1', 'Intro Titles')).toBe(true)
    await useSessionStore.getState().flush()
    const afterRenameJson = await window.editorHost!.session!.projectJson()
    projectSessionJsonToStores(afterRenameJson, captureUiDisplayMeta())
    expect(useCompositionsStore.getState().getComposition('comp-1')?.name).toBe('Intro Titles')
    expect(useItemsStore.getState().itemById['ci-root']?.label).toBe('Intro Titles')
    expect(useItemsStore.getState().itemById['ci-root']?.sourceFrameOffset).toEqual({ num: 4, den: 5 })

    setInOutPointsWithoutHistory(40, 90)
    setInOutPoints(40, 90)
    await useSessionStore.getState().flush()
    const afterDragJson = await window.editorHost!.session!.projectJson()
    projectSessionJsonToStores(afterDragJson, captureUiDisplayMeta())
    expect(useMarkersStore.getState().inPoint).toBe(40)
    expect(useMarkersStore.getState().outPoint).toBe(90)

    clearInPoint()
    clearOutPoint()
    await useSessionStore.getState().flush()
    projectSessionJsonToStores(await window.editorHost!.session!.projectJson(), captureUiDisplayMeta())
    expect(useMarkersStore.getState().inPoint).toBeNull()
    expect(useMarkersStore.getState().outPoint).toBeNull()

    setVectorDimensionsSeparated('clip-1', 'position', false)
    await useSessionStore.getState().flush()
    projectSessionJsonToStores(await window.editorHost!.session!.projectJson(), captureUiDisplayMeta())
    expect(useKeyframesStore.getState().keyframesByItemId['clip-1']?.separatedVectorProperties ?? []).toEqual([])

    setVectorDimensionsSeparated('clip-1', 'scale', true)
    await useSessionStore.getState().flush()
    const separatedJson = await window.editorHost!.session!.projectJson()
    projectSessionJsonToStores(separatedJson, captureUiDisplayMeta())
    expect(useKeyframesStore.getState().keyframesByItemId['clip-1']?.separatedVectorProperties).toEqual(['scale'])

    await hydrateTimelineStoresFromProject(JSON.parse(separatedJson) as Project)
    expect(buildCanonicalProjectSnapshot()!.timeline.items.find(i => i.id === 'ci-root')?.sourceFrameOffset)
      .toEqual({ num: 4, den: 5 })
    expect(useKeyframesStore.getState().keyframesByItemId['clip-1']?.separatedVectorProperties).toEqual(['scale'])
  })

  it('returns the new marker id from studio.markers.add() when inserting earlier than existing markers', async () => {
    useItemsStore.getState().setItems([makeClip({ id: 'clip-1', trackId: 't1', from: 0, durationInFrames: 200 })])
    useMarkersStore.getState().setMarkers([])
    installTestSessionBridge()

    const api = createMarkersApi()
    const idLate = api.add({ frame: 100, label: 'Late' })
    const idEarly = api.add({ frame: 10, label: 'Early' })
    await useSessionStore.getState().flush()

    expect(idEarly).not.toBe(idLate)
    expect(api.list().find((m) => m.id === idEarly)?.frame).toBe(10)
    expect(api.list().find((m) => m.id === idLate)?.frame).toBe(100)

    api.remove(idEarly)
    await useSessionStore.getState().flush()
    expect(api.list().map((m) => m.id)).toEqual([idLate])
  })

  it('does not resurrect cleared parentTrackId or color from displayMeta across ungroup/undo/redo and group/undo', async () => {
    const grp = makeTimelineTrack({
      id: 'grp-1',
      name: 'Group 1',
      kind: 'video',
      order: 0,
      isGroup: true,
      isCollapsed: false,
    })
    const child = makeTimelineTrack({
      id: 't1',
      name: 'Layer 1',
      kind: 'video',
      order: 1,
      color: '#ff0000',
      parentTrackId: 'grp-1',
    })
    useItemsStore.getState().setTracks([grp, child])
    useItemsStore.getState().setItems([])
    installTestSessionBridge()

    const ungroupedChild = makeTimelineTrack({
      id: 't1',
      name: 'Layer 1',
      kind: 'video',
      order: 0,
    })
    setTracks([ungroupedChild])
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().tracks[0]?.parentTrackId).toBeUndefined()
    expect(useItemsStore.getState().tracks[0]?.color).toBeUndefined()

    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().tracks.find((t) => t.id === 't1')?.parentTrackId).toBe('grp-1')
    expect(useItemsStore.getState().tracks.find((t) => t.id === 't1')?.color).toBe('#ff0000')

    await useSessionStore.getState().redo()
    expect(useItemsStore.getState().tracks).toHaveLength(1)
    expect(useItemsStore.getState().tracks[0]?.parentTrackId).toBeUndefined()
    expect(useItemsStore.getState().tracks[0]?.color).toBeUndefined()

    const freshGroup = makeTimelineTrack({
      id: 'grp-2',
      name: 'Group 2',
      kind: 'video',
      order: 0,
      isGroup: true,
      isCollapsed: false,
    })
    setTracks([freshGroup, { ...ungroupedChild, order: 1, parentTrackId: 'grp-2' }])
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().tracks.find((t) => t.id === 't1')?.parentTrackId).toBe('grp-2')

    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().tracks).toHaveLength(1)
    expect(useItemsStore.getState().tracks[0]?.parentTrackId).toBeUndefined()
  })

  it('syncs inactive subcomposition transcriptCaptions to Rust Session so projections keep them', async () => {
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-sub',
        name: 'Sub',
        editorKind: 'sequence',
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 90,
        tracks: [makeTimelineTrack({ id: 'ct1', name: 'V1', kind: 'video', order: 0 })],
        items: [
          makeClip({
            id: 'sub-clip',
            trackId: 'ct1',
            transcriptCaptions: {
              type: 'transcript',
              mediaId: 'm1',
              enabled: true,
              updatedAt: 1,
              cues: [{ id: 'c1', startSeconds: 0, endSeconds: 1, text: 'old' }],
            },
          }),
        ],
        transitions: [],
        keyframes: [],
      },
    ])
    useItemsStore.getState().setItems([])
    installTestSessionBridge()

    const updated = syncInactiveTranscriptCaptions((scopeItems) => ({
      updatedClipCount: scopeItems.length,
      items: scopeItems.map((item) => ({
        ...item,
        transcriptCaptions: {
          type: 'transcript' as const,
          mediaId: 'm1',
          enabled: true,
          updatedAt: 2,
          cues: [{ id: 'c1', startSeconds: 0, endSeconds: 1, text: 'fresh' }],
        },
      })),
    }))
    expect(updated).toBe(1)
    await useSessionStore.getState().flush()

    const rustJson = await window.editorHost!.session!.projectJson()
    projectSessionJsonToStores(rustJson, captureUiDisplayMeta())
    const subClip = useCompositionsStore.getState().getComposition('comp-sub')?.items[0] as VideoItem
    expect(subClip?.transcriptCaptions?.cues[0]?.text).toBe('fresh')
  })
})
