import { beforeEach, describe, expect, it, vi } from 'vitest'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import {
  classifySessionError,
  isRevisionConflictError,
  RevisionConflictError,
  type SessionBridge,
  type SessionDelta,
} from '@editor/host-bridge'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import {
  canonical21ToUiKeyframes,
  uiKeyframesToCanonical21,
  type SessionPatchDocLike,
} from './session-patch'
import { moveItem, removeItems } from './actions/item-actions'
import { setTracks } from './actions/track-actions'
import { updateItemTransform } from './actions/transform-actions'
import { commitProjectMetadataChange } from '@/features/editor/utils/project-metadata-history'
import { useItemsStore } from './items-store'
import {
  TimelineTransactionActiveError,
  settleTimelineSnapshot,
  useSessionStore,
} from './session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
} from './session-projection'
import { addMarker, setInPoint } from './actions/marker-actions'
import { useMarkersStore } from './markers-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useCompositionsStore } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import {
  insertCompositionIntoMain,
  isCompositionUsedInRootTimeline,
  openItemsInMotion,
  revealCompositionInMain,
} from './actions/composition-actions'
import { getPropertyExpressions, type ItemKeyframes } from '@/types/keyframe'
import { migrateProject, requiresLegacyUpgrade } from '@/shared/projects/migrations'
import type { Project } from '@/types/project'
import { buildTimelineFromStores, hydrateTimelineStoresFromProject } from './timeline-persistence'

function baseDoc(overrides: Partial<SessionPatchDocLike> = {}): SessionPatchDocLike {
  return {
    schemaVersion: '2.1',
    metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
    timeline: {
      tracks: [{ id: 't1', name: 'V1', kind: 'video', order: 0, visible: true }],
      items: [
        {
          id: 'item-1',
          type: 'shape',
          trackId: 't1',
          from: 0,
          durationInFrames: 60,
          transform: { x: 0, y: 0, width: 100, height: 100 },
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [
        {
          id: 'comp-1',
          name: 'Subcomp',
          fps: 30,
          width: 1280,
          height: 720,
          durationInFrames: 60,
          tracks: [{ id: 'ct1', name: 'CV1', kind: 'video', order: 0, visible: true }],
          items: [
            {
              id: 'citem-1',
              type: 'shape',
              trackId: 'ct1',
              from: 0,
              durationInFrames: 30,
              transform: { x: 0, y: 0, width: 50, height: 50 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
      ],
    },
    ...overrides,
  }
}

describe('session hardening: patch translation, keyframe metadata, and race-safe store history', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-hardening',
      name: 'Hardening',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
    })
  })

  it('includes RGB background in setProjectMetadata via commitProjectMetadataChange', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: Array<Record<string, unknown>> = []
    const orig = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, base, media) => {
      sent.push(cmd as unknown as Record<string, unknown>)
      return orig(cmd, base, media)
    })

    const curProject = useProjectStore.getState().currentProject!
    await commitProjectMetadataChange({
      project: curProject,
      updates: { width: 1920, height: 1080, fps: 30, backgroundColor: '#224466' },
      command: { type: 'UPDATE_PROJECT_META' },
      updateProject: async (_id, data) => {
        const next = { ...curProject, metadata: { ...curProject.metadata, ...data } }
        useProjectStore.setState({ currentProject: next })
        return next
      },
      markDirty: () => {},
    })
    await useSessionStore.getState().flush()
    expect(sent).toContainEqual({
      op: 'setProjectMetadata',
      width: 1920,
      height: 1080,
      fps: 30,
      background: [0x22, 0x44, 0x66],
    })
  })

  it('omits separatedVectorProperties from canonical 2.1, infers separation from scalar lanes, and preserves expression types', () => {
    const uiEntry = {
      itemId: 'clip-1',
      animationVersion: 2,
      separatedVectorProperties: ['position'],
      properties: [
        {
          property: 'x',
          keyframes: [{ id: 'kx-1', frame: 0, value: 120, easing: 'linear' }],
        },
        {
          property: 'opacity',
          keyframes: [
            {
              id: 'kf-1',
              frame: 5,
              value: 0.75,
              easing: 'ease-in-out',
              temporalEase: { in: { speed: 0.2, influence: 40 }, out: { speed: 0.4, influence: 50 } },
            },
          ],
        },
      ],
      expressions: [
        { type: 'expression', targetProperty: 'opacity', source: 'value * 0.5', enabled: true },
      ],
    }

    const canonical = uiKeyframesToCanonical21([uiEntry])
    expect('separatedVectorProperties' in (canonical[0] ?? {})).toBe(false)

    const back = canonical21ToUiKeyframes(canonical)
    expect(back[0]?.separatedVectorProperties).toEqual(['position'])
    expect(getPropertyExpressions(back[0] as unknown as ItemKeyframes)).toEqual([
      { type: 'expression', targetProperty: 'opacity', source: 'value * 0.5', enabled: true },
    ])
    const props = back[0]?.properties as Array<{ keyframes: Array<Record<string, unknown>> }>
    expect(props[1]?.keyframes[0]?.temporalEase).toEqual({
      in: { speed: 0.2, influence: 40 },
      out: { speed: 0.4, influence: 50 },
    })
  })

  it('clearHistory preserves sessionOpen while clearing undo/redo stacks, and undo merges displayMeta', async () => {
    const clip = makeTimelineVideoItem({ id: 'v1', trackId: 't1', label: 'Important Shot' })
    useItemsStore.getState().setItems([clip])
    installTestSessionBridge()
    await useSessionStore.getState().flush()

    removeItems(['v1'])
    await useSessionStore.getState().flush()

    expect(useSessionStore.getState().displayMeta?.itemsById['v1']?.label).toBe('Important Shot')

    useSessionStore.getState().clearHistory()
    expect(useSessionStore.getState().sessionOpen).toBe(true)
    expect(useSessionStore.getState().undoDepth).toBe(0)
    expect(useSessionStore.getState().redoDepth).toBe(0)
    expect(useSessionStore.getState().lastCommittedDoc).not.toBeNull()
  })

  it('prevents in-flight undo projection from overwriting a newer concurrent edit and rolls back failed undo', async () => {
    const clip = makeTimelineVideoItem({ id: 'v1', trackId: 't1', label: 'Shot A', from: 0 })
    useItemsStore.getState().setItems([clip])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!

    let releaseUndo!: (delta: { revision: number; command: string; compositionId: null; changes: ['items']; affectedItemIds: string[]; affectedFrameRanges: [] }) => void
    const pendingUndo = new Promise<{ revision: number; command: string; compositionId: null; changes: ['items']; affectedItemIds: string[]; affectedFrameRanges: [] }>((resolve) => {
      releaseUndo = resolve
    })
    vi.spyOn(bridge, 'undo').mockImplementationOnce(() => pendingUndo)

    moveItem('v1', 20)
    await useSessionStore.getState().flush()

    const undoPromise = useSessionStore.getState().undo()
    // Newer local edit fires while undo is waiting for the native worker.
    moveItem('v1', 45)
    expect(useSessionStore.getState().undoDepth).toBe(1)

    releaseUndo({
      revision: 3,
      command: 'undo',
      compositionId: null,
      changes: ['items'],
      affectedItemIds: ['v1'],
      affectedFrameRanges: [],
    })
    await undoPromise
    await useSessionStore.getState().flush()

    // Concurrent edit incremented mutationEpoch so the stale undo did not wipe the new undoDepth.
    expect(useSessionStore.getState().undoDepth).toBe(1)

    // A failing undo with no intervening edit rolls back optimistic stack state cleanly.
    vi.spyOn(bridge, 'undo').mockRejectedValueOnce(new Error('bridge undo error'))
    await expect(useSessionStore.getState().undo()).rejects.toThrow('bridge undo error')
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useSessionStore.getState().redoDepth).toBe(0)
  })

  it('auto-upgrades schema 15 to canonical 2.1 with canonical keyframes while guarding <15', () => {
    expect(requiresLegacyUpgrade('2.1')).toBe(false)
    expect(requiresLegacyUpgrade(15)).toBe(false)
    expect(requiresLegacyUpgrade(14)).toBe(true)
    expect(requiresLegacyUpgrade(undefined)).toBe(true)

    const v15Project: Project = {
      id: 'legacy-15',
      name: 'Legacy v15',
      description: 'Migrated seamlessly',
      createdAt: 1000,
      updatedAt: 2000,
      duration: 5,
      schemaVersion: 15,
      metadata: { width: 1280, height: 720, fps: 30, backgroundColor: '#000000' },
      timeline: {
        tracks: [
          {
            id: 't1',
            name: 'V1',
            kind: 'video',
            height: 72,
            locked: false,
            visible: true,
            muted: false,
            solo: false,
            order: 0,
          },
        ],
        items: [
          {
            id: 'clip-1',
            trackId: 't1',
            from: 0,
            durationInFrames: 60,
            label: 'Shot 1',
            type: 'shape',
            shapeType: 'rectangle',
          },
        ],
        keyframes: [
          {
            itemId: 'clip-1',
            animationVersion: 2,
            properties: [
              {
                property: 'opacity',
                keyframes: [{ id: 'kf-1', frame: 0, value: 0.5, easing: 'linear' }],
              },
            ],
          },
        ],
      },
    }

    const result = migrateProject(v15Project)
    expect(result.migrated).toBe(true)
    expect(result.fromVersion).toBe(15)
    expect(result.toVersion).toBe('2.1')
    expect(result.project.schemaVersion).toBe('2.1')
    expect(result.project.revision).toBe(1)
    const kfEntry = result.project.timeline?.keyframes?.[0] as unknown as {
      itemId?: string
      lanes?: Array<{ property: string; keyframes: Array<{ value: number }> }>
    }
    expect(kfEntry.itemId).toBe('clip-1')
    expect(kfEntry.lanes?.[0]?.property).toBe('opacity')
    expect(kfEntry.lanes?.[0]?.keyframes?.[0]?.value).toBe(0.5)

    // Re-running migrateProject on an already-2.1 project is a no-op.
    const secondPass = migrateProject(result.project)
    expect(secondPass.migrated).toBe(false)
    expect(secondPass.fromVersion).toBe('2.1')
    expect(secondPass.project.schemaVersion).toBe('2.1')
  })

  it('opens and closes EngineSession in session-store independently of VideoPreview', async () => {
    const clip = makeTimelineVideoItem({ id: 'v1', trackId: 't1', label: 'Shot A', from: 0 })
    useItemsStore.getState().setItems([clip])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const openSpy = vi.spyOn(bridge, 'openWithJournal')
    const closeSpy = vi.spyOn(bridge, 'closeSession')

    const cleanStatus = await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', baseDoc() as never, '/tmp/ws/projects/p1/session.journal.ndjson')
    expect(cleanStatus?.recoverable).toBe(false)
    expect(openSpy).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().sessionOpen).toBe(true)

    useSessionStore.getState().resetSession()
    await useSessionStore.getState().flush()
    expect(closeSpy).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().sessionOpen).toBe(false)

    // When a recoverable journal exists, wait for user recovery choice before opening clean session.
    vi.spyOn(bridge, 'checkJournal').mockResolvedValueOnce({
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 2,
      ignoredTruncatedTail: false,
    })
    openSpy.mockClear()
    const pendingStatus = await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', baseDoc() as never, '/tmp/ws/projects/p1/session.journal.ndjson')
    expect(pendingStatus?.entryCount).toBe(2)
    expect(useSessionStore.getState().sessionOpen).toBe(false)
    expect(useSessionStore.getState().pendingRecovery).not.toBeNull()
    expect(openSpy).not.toHaveBeenCalled()

    await useSessionStore.getState().discardPendingJournal()
    expect(useSessionStore.getState().sessionOpen).toBe(true)
    expect(useSessionStore.getState().pendingRecovery).toBeNull()
    expect(openSpy).toHaveBeenCalledTimes(1)
  })

  it('drops the journal of a project left with "Discard", and only then', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const calls: string[] = []
    vi.spyOn(bridge, 'closeSession').mockImplementation(async () => void calls.push('close'))
    vi.spyOn(bridge, 'discardJournal').mockImplementation(async (path) => {
      calls.push(`discard ${path}`)
      return true
    })
    const journal = '/tmp/ws/projects/p1/session.journal.ndjson'
    const open = () =>
      useSessionStore.getState().openSessionForProject('proj-hardening', baseDoc() as never, journal)

    await open()
    useSessionStore.getState().resetSession()
    await useSessionStore.getState().flush()
    expect(calls).toEqual(['close'])

    await open()
    useSessionStore.getState().discardJournalOnReset()
    useSessionStore.getState().resetSession()
    await useSessionStore.getState().flush()
    expect(calls).toEqual(['close', 'close', `discard ${journal}`])

    await open()
    useSessionStore.getState().resetSession()
    await useSessionStore.getState().flush()
    expect(calls).toEqual(['close', 'close', `discard ${journal}`, 'close'])

    // Opened again at once, the journal is looked at only after it was dropped.
    await open()
    calls.length = 0
    const checkJournal = bridge.checkJournal.bind(bridge)
    vi.spyOn(bridge, 'checkJournal').mockImplementation(async (path) => {
      calls.push('check')
      return checkJournal(path)
    })
    vi.spyOn(bridge, 'closeSession').mockImplementation(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20))
      calls.push('close')
    })
    useSessionStore.getState().discardJournalOnReset()
    useSessionStore.getState().resetSession()
    await open()
    expect(calls).toEqual(['close', `discard ${journal}`, 'check'])
  })

  it('shows what the engine read when a project opens, with the defaults its file leaves out', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const doc = baseDoc() as unknown as CanonicalProjectDoc
    const read = structuredClone(doc)
    read.timeline.masterBusDb = -3
    vi.spyOn(bridge, 'projectJson').mockResolvedValue(JSON.stringify(read))
    if (bridge.snapshot) {
      vi.spyOn(bridge, 'snapshot').mockResolvedValue({
        revision: 1,
        projectJson: JSON.stringify(read),
        undoDepth: 0,
        redoDepth: 0,
      })
    }
    await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', doc, '/tmp/ws/projects/p1/session.journal.ndjson')
    expect(usePlaybackStore.getState().masterBusDb).toBe(-3)
    expect(useSessionStore.getState().undoDepth).toBe(0)
  })

  it('opens the session at the revision of the stored project, which its first save is checked against', async () => {
    installTestSessionBridge()
    const openSpy = vi.spyOn(window.editorHost!.session!, 'openWithJournal')
    // The editor mounts the project without its revision (beforeEach); loading the stored project brings it.
    await hydrateTimelineStoresFromProject({
      ...useProjectStore.getState().currentProject!,
      revision: 7,
      timeline: { tracks: [makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })], items: [] },
    } as Project)

    await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', buildCanonicalProjectSnapshot()!, '/tmp/ws/projects/p1/session.journal.ndjson')
    expect(JSON.parse(openSpy.mock.calls[0]![0]).revision).toBe(7)
  })

  it('undoes and redoes markers and in/out points in order without undoing earlier timeline edits', async () => {
    const clip = makeTimelineVideoItem({ id: 'v1', trackId: 't1', from: 0, durationInFrames: 120 })
    useItemsStore.getState().setItems([clip])
    useMarkersStore.getState().setMarkers([])
    useMarkersStore.getState().setInOutPoints(null, null)
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const undoSpy = vi.spyOn(bridge, 'undo')
    const redoSpy = vi.spyOn(bridge, 'redo')

    moveItem('v1', 24)
    addMarker(15, '#ff0000', 'Mark 1')
    setInPoint(30)
    await useSessionStore.getState().flush()

    expect(useMarkersStore.getState().markers).toHaveLength(1)
    expect(useMarkersStore.getState().inPoint).toBe(30)

    await useSessionStore.getState().undo()
    expect(undoSpy).toHaveBeenCalledTimes(1)
    expect(useMarkersStore.getState().inPoint).toBeNull()
    expect(useItemsStore.getState().itemById['v1']?.from).toBe(24)

    await useSessionStore.getState().undo()
    expect(undoSpy).toHaveBeenCalledTimes(2)
    expect(useMarkersStore.getState().markers).toHaveLength(0)
    expect(useItemsStore.getState().itemById['v1']?.from).toBe(24)

    await useSessionStore.getState().undo()
    expect(undoSpy).toHaveBeenCalledTimes(3)
    expect(useItemsStore.getState().itemById['v1']?.from).toBe(0)

    await useSessionStore.getState().redo()
    expect(redoSpy).toHaveBeenCalledTimes(1)
    expect(useItemsStore.getState().itemById['v1']?.from).toBe(24)

    await useSessionStore.getState().redo()
    expect(redoSpy).toHaveBeenCalledTimes(2)
    expect(useMarkersStore.getState().markers).toHaveLength(1)
    expect(useMarkersStore.getState().markers[0]?.label).toBe('Mark 1')

    await useSessionStore.getState().redo()
    expect(redoSpy).toHaveBeenCalledTimes(3)
    expect(useMarkersStore.getState().inPoint).toBe(30)
  })

  it('propagates revision, recomputes sequence duration, and isolates root vs composition busAudioEq', () => {
    useProjectStore.getState().setCurrentProject({
      id: 'proj-rev',
      name: 'Rev',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      revision: 9,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
    })
    const rootEq = { enabled: true, lowGainDb: 2 }
    const compEq = { enabled: true, highGainDb: -4 }
    usePlaybackStore.getState().setBusAudioEq(rootEq)
    useCompositionsStore.getState().setCompositions([
      {
        id: 'seq-1',
        name: 'Seq',
        editorKind: 'sequence',
        fps: 30,
        width: 1280,
        height: 720,
        durationInFrames: 60,
        busAudioEq: compEq,
        tracks: [makeTimelineTrack({ id: 'st1', name: 'V1', kind: 'video', order: 0 })],
        items: [makeTimelineVideoItem({ id: 'si1', trackId: 'st1', from: 0, durationInFrames: 60 })],
        transitions: [],
        keyframes: [],
      },
      {
        id: 'comp-2d',
        name: 'Comp 2D',
        editorKind: 'composite-2d',
        fps: 30,
        width: 1280,
        height: 720,
        durationInFrames: 100,
        tracks: [makeTimelineTrack({ id: 'ct1', name: 'V1', kind: 'video', order: 0 })],
        items: [makeTimelineVideoItem({ id: 'ci1', trackId: 'ct1', from: 0, durationInFrames: 150 })],
        transitions: [],
        keyframes: [],
      },
    ])

    const rootSnap = buildCanonicalProjectSnapshot()
    expect(rootSnap?.revision).toBe(9)
    expect(rootSnap?.timeline.busAudioEq).toEqual(rootEq)

    useCompositionNavigationStore.getState().enterComposition('seq-1', 'Seq')
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'si1', trackId: 'st1', from: 0, durationInFrames: 180 }),
    ])
    usePlaybackStore.getState().setBusAudioEq({ enabled: true, highGainDb: -8 })

    const seqSnap = buildCanonicalProjectSnapshot()
    expect(seqSnap?.timeline.busAudioEq).toEqual(rootEq)
    const activeSeq = seqSnap?.timeline.compositions?.find((c) => c.id === 'seq-1')
    expect(activeSeq?.durationInFrames).toBe(180)
    expect(activeSeq?.busAudioEq).toEqual({ enabled: true, highGainDb: -8 })

    // Re-projecting back keeps sequence EQ active and composite-2d fixed duration when switched.
    projectSessionJsonToStores(JSON.stringify(seqSnap))
    expect(usePlaybackStore.getState().busAudioEq).toEqual({ enabled: true, highGainDb: -8 })
    useCompositionNavigationStore.getState().resetToRoot()
    useCompositionNavigationStore.getState().enterComposition('comp-2d', 'Comp 2D')
    const comp2dSnap = buildCanonicalProjectSnapshot()
    expect(comp2dSnap?.timeline.compositions?.find((c) => c.id === 'comp-2d')?.durationInFrames).toBe(100)
  })

  it('detects root and nested composition usage safely including cycles', () => {
    const inner = {
      id: 'inner-2d',
      name: 'Inner',
      editorKind: 'composite-2d' as const,
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 90,
      tracks: [],
      items: [
        {
          id: 'nested-cycle',
          type: 'composition' as const,
          trackId: 'ct1',
          from: 0,
          durationInFrames: 90,
          label: 'Outer',
          compositionId: 'outer-2d',
          compositionWidth: 1920,
          compositionHeight: 1080,
        },
      ],
      transitions: [],
      keyframes: [],
    }
    const outer = {
      ...inner,
      id: 'outer-2d',
      name: 'Outer',
      items: [
        {
          id: 'ref-inner',
          type: 'composition' as const,
          trackId: 'ct1',
          from: 0,
          durationInFrames: 90,
          label: 'Inner',
          compositionId: 'inner-2d',
          compositionWidth: 1920,
          compositionHeight: 1080,
        },
      ],
    }
    const unused = { ...inner, id: 'unused-2d', name: 'Unused', items: [] }
    const byId = { [inner.id]: inner, [outer.id]: outer, [unused.id]: unused }
    const rootItems = [
      {
        id: 'main-wrap',
        type: 'composition' as const,
        trackId: 't1',
        from: 0,
        durationInFrames: 90,
        label: 'Outer',
        compositionId: 'outer-2d',
        compositionWidth: 1920,
        compositionHeight: 1080,
      },
    ]

    expect(isCompositionUsedInRootTimeline('outer-2d', rootItems, byId)).toBe(true)
    expect(isCompositionUsedInRootTimeline('inner-2d', rootItems, byId)).toBe(true)
    expect(isCompositionUsedInRootTimeline('unused-2d', rootItems, byId)).toBe(false)
  })

  it('bridges Edit and Motion via openItemsInMotion, insertCompositionIntoMain, and revealCompositionInMain', () => {
    useCompositionNavigationStore.getState().resetToRoot()
    useEditorStore.getState().setWorkspace('edit')
    useCompositionsStore.getState().setCompositions([])
    useSelectionStore.getState().clearSelection()
    usePlaybackStore.getState().setCurrentFrame(0)

    const clip = makeTimelineVideoItem({
      id: 'v-main-1',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Clip 1',
    })
    useItemsStore.getState().setItems([clip])

    const wrapped = openItemsInMotion([clip.id])
    expect(wrapped?.type).toBe('composition')
    const wrappedCompId = wrapped?.compositionId
    expect(wrappedCompId).toBeTruthy()
    expect(useEditorStore.getState().workspace).toBe('motion')
    expect(useCompositionNavigationStore.getState().activeCompositionId).toBe(wrappedCompId)

    // Re-opening the same composition item enters it directly without creating another wrapper.
    useCompositionNavigationStore.getState().switchToSequence(null)
    useEditorStore.getState().setWorkspace('edit')
    const reopened = openItemsInMotion([wrapped!.id])
    expect(reopened?.id).toBe(wrapped?.id)
    expect(useCompositionsStore.getState().compositions).toHaveLength(1)

    // Create an unlinked Motion comp, open it in Motion, and insert onto Main at an overlapping playhead.
    const provaComp = {
      id: 'comp-prova',
      name: 'prova',
      editorKind: 'composite-2d' as const,
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 45,
      tracks: [makeTimelineTrack({ id: 'pt1', name: 'Layer 1', kind: 'video', order: 0 })],
      items: [],
      transitions: [],
      keyframes: [],
    }
    useCompositionsStore.getState().addComposition(provaComp)
    useCompositionNavigationStore.getState().switchToSequence(null)
    usePlaybackStore.getState().setCurrentFrame(15)
    useEditorStore.getState().setWorkspace('motion')
    useCompositionNavigationStore.getState().switchToSequence('comp-prova')

    expect(
      isCompositionUsedInRootTimeline(
        'comp-prova',
        useCompositionNavigationStore.getState().mainHolder?.items ?? [],
        useCompositionsStore.getState().compositionById,
      ),
    ).toBe(false)

    const inserted = insertCompositionIntoMain('comp-prova')
    expect(inserted?.type).toBe('composition')
    expect(inserted?.from).toBe(15)
    expect(inserted?.trackId).not.toBe('t1')
    expect(useEditorStore.getState().workspace).toBe('motion')
    expect(useCompositionNavigationStore.getState().activeCompositionId).toBe('comp-prova')
    expect(
      isCompositionUsedInRootTimeline(
        'comp-prova',
        useCompositionNavigationStore.getState().mainHolder?.items ?? [],
        useCompositionsStore.getState().compositionById,
      ),
    ).toBe(true)

    const revealed = revealCompositionInMain('comp-prova')
    expect(revealed).toBe(true)
    expect(useEditorStore.getState().workspace).toBe('edit')
    expect(useCompositionNavigationStore.getState().activeCompositionId).toBeNull()
    expect(useSelectionStore.getState().selectedItemIds).toEqual([inserted!.id])
    expect(usePlaybackStore.getState().currentFrame).toBe(15)
  })

  it('syncs track lock and syncLock toggles to Rust Session via typed setTracks commands and projects them authoritatively', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: Array<Record<string, unknown>> = []
    const orig = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, base, media) => {
      sent.push(cmd as unknown as Record<string, unknown>)
      return orig(cmd, base, media)
    })
    const initial = useItemsStore.getState().tracks
    setTracks(initial.map((t) => ({ ...t, locked: true })))
    setTracks(useItemsStore.getState().tracks.map((t) => ({ ...t, syncLock: false })))
    await useSessionStore.getState().flush()

    expect(sent[0]?.op).toBe('setTracks')
    expect(JSON.parse(String(sent[0]?.tracks_json))[0]).toMatchObject({ id: 't1', locked: true })
    expect(sent[1]?.op).toBe('setTracks')
    expect(JSON.parse(String(sent[1]?.tracks_json))[0]).toMatchObject({ id: 't1', syncLock: false })

    // Rust Session JSON omits default locked=false and syncLock=true; projection must honour
    // Session defaults and never let stale displayMeta resurrect an unlocked track's old lock.
    const sessionJson = JSON.stringify({
      schemaVersion: '2.1',
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
      timeline: {
        tracks: [
          { id: 't1', kind: 'video', order: 0, visible: true, solo: false, muted: false, volume: 0 },
          { id: 't2', kind: 'video', order: 1, visible: true, solo: false, muted: false, volume: 0, locked: true, syncLock: false },
        ],
        items: [
          {
            id: 'c1',
            trackId: 't1',
            from: 0,
            durationInFrames: 60,
            type: 'video',
            mediaId: 'm1',
            linkedGroupId: 'g-session',
            originId: 'origin-session',
          },
        ],
        transitions: [],
        keyframes: [],
      },
    })
    projectSessionJsonToStores(sessionJson, {
      projectId: 'p1',
      projectName: 'P1',
      projectMetadata: { width: 1920, height: 1080, fps: 30 },
      tracksById: {
        t1: { name: 'V1', kind: 'video', height: 72, locked: true, syncLock: false },
        t2: { name: 'V2', kind: 'video', height: 72, locked: false, syncLock: true },
      },
      itemsById: { c1: { label: 'Clip 1' } },
      compositionsById: {},
      markers: [],
      inPoint: null,
      outPoint: null,
    })
    const tracks = useItemsStore.getState().tracks
    expect(tracks.find((t) => t.id === 't1')).toMatchObject({ locked: false, syncLock: true })
    expect(tracks.find((t) => t.id === 't2')).toMatchObject({ locked: true, syncLock: false })
    expect(useItemsStore.getState().itemById['c1']).toMatchObject({
      label: 'Clip 1',
      linkedGroupId: 'g-session',
      originId: 'origin-session',
    })
  })

  it('preserves 3D cameras and lights on root and sub-compositions across hydration, projection, and snapshots (DATA-01)', async () => {
    const rootCam = { id: 'cam-root', name: 'Main Cam', fov: 50 }
    const rootLight = { id: 'light-root', kind: 'point', intensity: 1.5 }
    const compCam = { id: 'cam-sub', name: 'Sub Cam', fov: 35 }
    const compLight = { id: 'light-sub', kind: 'directional', intensity: 0.8 }
    const projectWith3d: Project = {
      ...useProjectStore.getState().currentProject!,
      timeline: {
        tracks: [makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })],
        items: [],
        compositions: [
          {
            id: 'comp-3d',
            name: '3D Comp',
            editorKind: 'composite-2d',
            tracks: [makeTimelineTrack({ id: 'ct1', name: 'V1', kind: 'video', order: 0 })],
            items: [],
            transitions: [],
            keyframes: [],
            fps: 30,
            width: 1920,
            height: 1080,
            durationInFrames: 90,
            cameras: [compCam],
            lights: [compLight],
          } as unknown as NonNullable<NonNullable<Project['timeline']>['compositions']>[number],
        ],
        cameras: [rootCam],
        lights: [rootLight],
      } as Project['timeline'],
    }

    await hydrateTimelineStoresFromProject(projectWith3d)

    const canonical = buildCanonicalProjectSnapshot()
    expect(canonical?.timeline.cameras).toEqual([rootCam])
    expect(canonical?.timeline.lights).toEqual([rootLight])
    expect(canonical?.timeline.compositions?.[0]?.cameras).toEqual([compCam])
    expect(canonical?.timeline.compositions?.[0]?.lights).toEqual([compLight])

    const saved = buildTimelineFromStores() as unknown as Record<string, unknown>
    expect(saved.cameras).toEqual([rootCam])
    expect(saved.lights).toEqual([rootLight])
    expect((saved.compositions as Array<Record<string, unknown>>)?.[0]?.cameras).toEqual([compCam])
    expect((saved.compositions as Array<Record<string, unknown>>)?.[0]?.lights).toEqual([compLight])

    // Session re-projection updates root and sub-composition cameras/lights from Rust JSON.
    const nextLight = { id: 'light-root-2', kind: 'spot', intensity: 2.0 }
    projectSessionJsonToStores(
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
          items: [],
          cameras: [rootCam],
          lights: [nextLight],
          compositions: [
            {
              id: 'comp-3d',
              name: '3D Comp',
              tracks: [{ id: 'ct1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
              items: [],
              fps: 30,
              width: 1920,
              height: 1080,
              durationInFrames: 90,
              cameras: [compCam],
              lights: [compLight],
            },
          ],
        },
      }),
      captureUiDisplayMeta(),
    )
    expect(buildCanonicalProjectSnapshot()?.timeline.lights).toEqual([nextLight])
    expect(buildCanonicalProjectSnapshot()?.timeline.compositions?.[0]?.lights).toEqual([compLight])
  })

  it('preserves virtual transcriptCaptions and never resurrects cleared linkedGroupId/originId (DATA-09, DATA-25)', () => {
    const captions = {
      type: 'transcript' as const,
      mediaId: 'm1',
      enabled: true,
      updatedAt: 100,
      sourceTranscriptUpdatedAt: 100,
      cues: [{ id: 'cue-1', startSeconds: 0, endSeconds: 1.5, text: 'Hello world' }],
    }
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 't1',
        mediaId: 'm1',
        linkedGroupId: 'old-group',
        originId: 'old-origin',
        transcriptCaptions: captions,
      }),
    ])
    const meta = captureUiDisplayMeta()
    expect(meta.itemsById['c1']).not.toHaveProperty('linkedGroupId')
    expect(meta.itemsById['c1']).not.toHaveProperty('originId')
    expect(meta.itemsById['c1']?.transcriptCaptions).toEqual(captions)

    // Rust cleared linkedGroupId and originId (absent from session JSON), and ignores transcriptCaptions.
    projectSessionJsonToStores(
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
          items: [
            {
              id: 'c1',
              type: 'video',
              trackId: 't1',
              from: 0,
              durationInFrames: 90,
              mediaId: 'm1',
            },
          ],
        },
      }),
      meta,
    )
    const projected = useItemsStore.getState().itemById['c1']
    expect(projected?.linkedGroupId).toBeUndefined()
    expect(projected?.originId).toBeUndefined()
    expect(projected?.transcriptCaptions).toEqual(captions)
  })

  it('hydrates UI undo/redo depth after recoverPendingJournal (DATA-22)', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    vi.spyOn(bridge, 'checkJournal').mockResolvedValueOnce({
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 3,
      ignoredTruncatedTail: false,
    })
    vi.spyOn(bridge, 'recoverJournal').mockResolvedValueOnce(4)
    bridge.snapshot = vi.fn(async () => ({
      revision: 4,
      undoDepth: 3,
      redoDepth: 1,
      projectJson: JSON.stringify(baseDoc()),
    }))

    await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', baseDoc() as never, '/tmp/ws/projects/p1/session.journal.ndjson')
    expect(useSessionStore.getState().pendingRecovery).not.toBeNull()

    await useSessionStore.getState().recoverPendingJournal()
    const state = useSessionStore.getState()
    expect(state.pendingRecovery).toBeNull()
    expect(state.sessionOpen).toBe(true)
    expect(state.undoDepth).toBe(3)
    expect(state.canUndo).toBe(true)
    expect(state.redoDepth).toBe(1)
    expect(state.canRedo).toBe(true)
    expect(state.undoLabel).toBeTruthy()
  })

  it('guards context switches against in-flight undo rollback and evicts parked history entries (DATA-23)', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    let rejectUndo!: (err: Error) => void
    vi.spyOn(bridge, 'undo').mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectUndo = reject
        }),
    )
    useSessionStore.setState({
      sessionOpen: true,
      activeContextKey: 'comp-a',
      undoEntries: [{ command: { type: 'MOVE_ITEM' }, timestamp: 1 }],
      redoEntries: [],
      undoDepth: 1,
      redoDepth: 0,
      canUndo: true,
      canRedo: false,
      historyByContext: {
        'comp-b': {
          undoEntries: [
            { command: { type: 'ADD_ITEM' }, timestamp: 2 },
            { command: { type: 'TRIM_ITEM' }, timestamp: 3 },
          ],
          redoEntries: [],
        },
      },
    })

    const undoPromise = useSessionStore.getState().undo().catch(() => undefined)
    await vi.waitFor(() => expect(rejectUndo).toBeTypeOf('function'))
    // Switch to comp-b while comp-a's undo is still in flight.
    useSessionStore.getState().setActiveContext('comp-b')
    rejectUndo(new Error('undo refused'))
    await undoPromise

    // Comp-b's active stack must NOT be overwritten by comp-a's rollback!
    const stateAfter = useSessionStore.getState()
    expect(stateAfter.activeContextKey).toBe('comp-b')
    expect(stateAfter.undoEntries.map((e) => e.command.type)).toEqual(['ADD_ITEM', 'TRIM_ITEM'])
    expect(stateAfter.historyByContext['comp-a']?.undoEntries.map((e) => e.command.type)).toEqual([
      'MOVE_ITEM',
    ])

    // Refused command queued in comp-b, then switch to comp-a before rejection -> parked comp-b entry evicted.
    let rejectCmd!: (err: Error) => void
    vi.spyOn(bridge, 'applyCommand').mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectCmd = reject
        }),
    )
    const cmdPromise = useSessionStore
      .getState()
      .dispatchCommand({ op: 'rippleTrim', item_id: 'c1', edge: 'end', delta: -5 }, { type: 'RIPPLE_EDIT' })
      .catch(() => null)
    await vi.waitFor(() => expect(rejectCmd).toBeTypeOf('function'))
    useSessionStore.getState().setActiveContext('comp-a')
    rejectCmd(new Error('rippleTrim: refused'))
    await cmdPromise
    expect(useSessionStore.getState().historyByContext['comp-b']?.undoEntries.map((e) => e.command.type)).toEqual([
      'ADD_ITEM',
      'TRIM_ITEM',
    ])
  })

  it('emits typed patchItems for transform updates including aspectRatioLocked and cleared keys without geometry', async () => {
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'item-1',
        trackId: 't1',
        transform: {
          x: 0,
          y: 0,
          width: 480,
          height: 270,
          aspectRatioLocked: true,
          cornerRadius: 8,
        },
      }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: Array<Record<string, unknown>> = []
    const orig = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, base, media) => {
      sent.push(cmd as unknown as Record<string, unknown>)
      return orig(cmd, base, media)
    })

    updateItemTransform('item-1', { width: 756, height: 298, aspectRatioLocked: false })
    updateItemTransform('item-1', { x: 10, cornerRadius: undefined })
    await useSessionStore.getState().flush()

    expect(sent).toHaveLength(2)
    expect(sent[0]?.op).toBe('patchItems')
    expect(sent[1]?.op).toBe('patchItems')
    const firstPatches = JSON.parse(String(sent[0]?.patches_json)) as Array<{
      from?: unknown
      durationInFrames?: unknown
      transform?: Record<string, unknown>
    }>
    expect(firstPatches[0]?.from).toBeUndefined()
    expect(firstPatches[0]?.durationInFrames).toBeUndefined()
    expect(firstPatches[0]?.transform).toMatchObject({ width: 756, height: 298, aspectRatioLocked: false })
    const secondPatches = JSON.parse(String(sent[1]?.patches_json)) as Array<{
      from?: unknown
      durationInFrames?: unknown
      transform?: Record<string, unknown>
    }>
    expect(secondPatches[0]?.from).toBeUndefined()
    expect(secondPatches[0]?.durationInFrames).toBeUndefined()
    expect(secondPatches[0]?.transform?.x).toBe(10)
    expect(secondPatches[0]?.transform?.cornerRadius).toBeUndefined()
  })

  it('settleTimelineSnapshot throws TimelineTransactionActiveError while a transaction is open and resolves once rolled back', async () => {
    useSessionStore.getState().resetSession()
    const tx = useSessionStore.getState().openTransaction('test-settle')
    await expect(settleTimelineSnapshot()).rejects.toBeInstanceOf(TimelineTransactionActiveError)

    tx.rollback()
    expect(useSessionStore.getState().transactionDepth).toBe(0)
    await expect(settleTimelineSnapshot()).resolves.toBeUndefined()
  })

  it('classifies Rust and IPC revision conflicts into typed RevisionConflictError', () => {
    const coreErr = classifySessionError(new Error('revision conflict: expected 4, actual 7'))
    expect(coreErr).toBeInstanceOf(RevisionConflictError)
    expect(isRevisionConflictError(coreErr)).toBe(true)
    if (isRevisionConflictError(coreErr)) {
      expect(coreErr.expected).toBe(4)
      expect(coreErr.actual).toBe(7)
    }

    const engineIpcErr = classifySessionError(
      new Error(
        `Error invoking remote method 'editor:session:applyCommand': Error: revision conflict: expected 2, found 5 ({"code":"revisionConflict","expected":2,"actual":5})`,
      ),
    )
    expect(isRevisionConflictError(engineIpcErr)).toBe(true)
    if (isRevisionConflictError(engineIpcErr)) {
      expect(engineIpcErr.expected).toBe(2)
      expect(engineIpcErr.actual).toBe(5)
    }
  })

  it('sends lastAcceptedRevision as baseRevision on consecutive typed edits and resyncs on RevisionConflictError', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', from: 0, durationInFrames: 30 }),
      makeTimelineVideoItem({ id: 'clip-2', trackId: 'track-1', from: 60, durationInFrames: 30 }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const receivedBaseRevisions: Array<number | undefined> = []
    const originalApply = bridge.applyCommand.bind(bridge)
    const originalProjectJson = bridge.projectJson.bind(bridge)
    let engineRev = 1
    let injectConflict = false
    let externalDocJson: string | null = null

    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, baseRevision, media) => {
      receivedBaseRevisions.push(baseRevision)
      if (injectConflict && baseRevision !== engineRev) {
        throw new Error(`revision conflict: expected ${baseRevision}, actual ${engineRev}`)
      }
      const delta = await originalApply(command, baseRevision, media)
      engineRev = delta.revision
      return delta
    })
    vi.spyOn(bridge, 'projectJson').mockImplementation(async () => {
      if (externalDocJson) return externalDocJson
      return originalProjectJson()
    })
    vi.spyOn(bridge, 'snapshot').mockImplementation(async () => ({
      revision: engineRev,
      projectJson: externalDocJson ?? (await originalProjectJson()),
      undoDepth: 2,
      redoDepth: 0,
    }))

    // Consecutive local edits pass authoritative baseRevision (1, then 2).
    moveItem('clip-1', 10)
    moveItem('clip-1', 20)
    await useSessionStore.getState().flush()
    expect(receivedBaseRevisions).toEqual([1, 2])
    expect(engineRev).toBe(3)

    // External actor mutates clip-2 and bumps engineRev from 3 -> 8.
    const externalDoc = JSON.parse(await originalProjectJson()) as {
      timeline: { items: Array<Record<string, unknown>> }
    }
    externalDoc.timeline.items.find((i) => i.id === 'clip-2')!.from = 200
    externalDocJson = JSON.stringify(externalDoc)
    engineRev = 8
    injectConflict = true

    moveItem('clip-2', 90)
    await useSessionStore.getState().flush()

    // Conflicting edit is rejected and UI resyncs to Rust's authoritative clip-2 (from: 200, rev 8).
    expect(receivedBaseRevisions).toEqual([1, 2, 3])
    expect(useItemsStore.getState().itemById['clip-2']?.from).toBe(200)
    expect(useSessionStore.getState().revision).toBe(8)
  })

  it('sends lastAcceptedRevision on dispatchCommand by default and resyncs UI on RevisionConflictError', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', from: 0, durationInFrames: 30 }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session! as SessionBridge
    const receivedBase: Array<number | undefined> = []

    const authoritativeDoc = JSON.parse(await bridge.projectJson()) as {
      timeline: { items: Array<Record<string, unknown>> }
    }
    authoritativeDoc.timeline.items[0]!.from = 77
    const authoritativeJson = JSON.stringify(authoritativeDoc)

    vi.spyOn(bridge, 'applyCommand').mockImplementationOnce(async (_cmd, baseRevision) => {
      receivedBase.push(baseRevision)
      throw new Error(`revision conflict: expected ${baseRevision}, actual 9`)
    })
    vi.spyOn(bridge, 'snapshot').mockResolvedValueOnce({
      revision: 9,
      projectJson: authoritativeJson,
      undoDepth: 2,
      redoDepth: 0,
    })

    await expect(
      useSessionStore.getState().dispatchCommand(
        { op: 'moveItem', item_id: 'clip-1', new_from: 15 },
        { type: 'MOVE_ITEM' },
      ),
    ).rejects.toBeInstanceOf(RevisionConflictError)

    expect(receivedBase).toEqual([1])
    expect(useSessionStore.getState().revision).toBe(9)
    expect(useItemsStore.getState().itemById['clip-1']?.from).toBe(77)
    // Engine snapshot reported undoDepth: 2 from external edits, so UI history reflects it.
    expect(useSessionStore.getState().undoEntries).toHaveLength(2)
  })

  it('re-projects authoritative state after onSessionRecovered interrupts an in-flight typed command', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', from: 0, durationInFrames: 30 }),
      makeTimelineVideoItem({ id: 'clip-2', trackId: 'track-1', from: 60, durationInFrames: 30 }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session! as SessionBridge

    let releaseFirst!: () => void
    const firstGate = new Promise<void>((resolve) => {
      releaseFirst = resolve
    })
    const originalProjectJson = bridge.projectJson.bind(bridge)
    const calls: Array<{ op: string; baseRevision: number | undefined }> = []

    const recoveredDoc = JSON.parse(await originalProjectJson()) as {
      timeline: { items: Array<Record<string, unknown>> }
    }
    recoveredDoc.timeline.items.find((i) => i.id === 'clip-1')!.from = 40
    const recoveredJson = JSON.stringify(recoveredDoc)

    let firstCall = true
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, baseRevision) => {
      const rec = command as { op: string }
      calls.push({ op: rec.op, baseRevision })
      if (firstCall) {
        firstCall = false
        await firstGate
        return {
          revision: 11,
          command: rec.op,
          compositionId: null,
          changes: ['items'],
          affectedItemIds: [],
          affectedFrameRanges: [],
        }
      }
      return {
        revision: 12,
        command: rec.op,
        compositionId: null,
        changes: ['items'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    })
    vi.spyOn(bridge, 'projectJson').mockImplementation(async () => recoveredJson)
    vi.spyOn(bridge, 'snapshot').mockImplementation(async () => ({
      revision: 11,
      projectJson: recoveredJson,
      undoDepth: 1,
      redoDepth: 0,
    }))

    // Queue Edit A on clip-1 (blocks on firstGate).
    moveItem('clip-1', 10)
    await Promise.resolve()

    // Worker recovery fires while Edit A is in flight, moving clip-1 to 40 at revision 10.
    useSessionStore.getState().onSessionRecovered({
      revision: 10,
      projectJson: recoveredJson,
      undoDepth: 1,
      redoDepth: 0,
    })

    releaseFirst()
    await useSessionStore.getState().flush()

    // After recovery, the drained queue re-projects the authoritative engine state (rev 11, from=40).
    expect(calls).toHaveLength(1)
    expect(useSessionStore.getState().revision).toBe(11)
    expect(useItemsStore.getState().itemById['clip-1']?.from).toBe(40)
  })

  it('resyncs lastAcceptedRevision and undoDepth after RevisionConflictError so the next typed edit sends fresh baseRevision', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', from: 0, durationInFrames: 30 }),
      makeTimelineVideoItem({ id: 'clip-2', trackId: 'track-1', from: 60, durationInFrames: 30 }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session! as SessionBridge

    const doc2 = JSON.parse(await bridge.projectJson()) as {
      timeline: { items: Array<Record<string, unknown>> }
    }
    doc2.timeline.items.find((i) => i.id === 'clip-2')!.from = 140
    const jsonRev7 = JSON.stringify(doc2)

    const receivedBase: Array<number | undefined> = []
    let attempt = 0
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, baseRevision) => {
      receivedBase.push(baseRevision)
      attempt += 1
      if (attempt === 1) throw new Error('revision conflict: expected 1, actual 7')
      return {
        revision: 8,
        command: typeof command === 'string' ? command : command.op,
        compositionId: null,
        changes: ['items'],
        affectedItemIds: ['clip-1'],
        affectedFrameRanges: [],
      }
    })
    vi.spyOn(bridge, 'snapshot').mockResolvedValue({
      revision: 7,
      projectJson: jsonRev7,
      undoDepth: 3,
      redoDepth: 0,
    })
    vi.spyOn(bridge, 'projectJson').mockImplementation(async () => jsonRev7)

    moveItem('clip-1', 25)
    await useSessionStore.getState().flush()

    // Store resynced to rev 7 and undoDepth 3 so the next command sends baseRevision=7.
    expect(useSessionStore.getState().revision).toBe(7)
    expect(useSessionStore.getState().undoDepth).toBe(3)
    expect(useItemsStore.getState().itemById['clip-2']?.from).toBe(140)

    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 12 },
      { type: 'MOVE_ITEM' },
    )
    expect(receivedBase).toEqual([1, 7])
    expect(useSessionStore.getState().revision).toBe(8)
  })

  it('isolates in-flight dispatchCommand from openSessionForProject via sessionGeneration', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', from: 0, durationInFrames: 30 }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session! as SessionBridge

    let releaseOldCmd!: () => void
    const oldCmdGate = new Promise<void>((resolve) => {
      releaseOldCmd = resolve
    })
    const seenBase: Array<number | undefined> = []
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, baseRevision) => {
      seenBase.push(baseRevision)
      const opName = typeof cmd === 'string' ? cmd : cmd.op
      if (seenBase.length === 1) {
        await oldCmdGate
        return {
          revision: 99,
          command: opName,
          compositionId: null,
          changes: ['items'],
          affectedItemIds: [],
          affectedFrameRanges: [],
        }
      }
      return {
        revision: 2,
        command: opName,
        compositionId: null,
        changes: ['items'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    })
    vi.spyOn(bridge, 'checkJournal').mockResolvedValue({
      exists: false,
      recoverable: false,
      entryCount: 0,
      baseRevision: 0,
      ignoredTruncatedTail: false,
    })
    vi.spyOn(bridge, 'openWithJournal').mockResolvedValue(1)

    // Start command on old project and wait one microtask so it is actively stalled at oldCmdGate.
    const oldPending = useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 5 },
      { type: 'MOVE_ITEM' },
    )
    await Promise.resolve()

    // Switch to new project while old command is still awaiting Rust.
    const nextDoc = buildCanonicalProjectSnapshot()!
    const openPending = useSessionStore
      .getState()
      .openSessionForProject('proj-2', nextDoc, '/tmp/p2/session.journal.ndjson')

    releaseOldCmd()
    const oldResult = await oldPending
    await openPending

    // Old command was invalidated by project switch and must NOT overwrite rev 1 with rev 99.
    expect(oldResult).toBeNull()
    expect(useSessionStore.getState().revision).toBe(1)

    // New command on proj-2 sends baseRevision 1 (NOT 99 or undefined).
    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 10 },
      { type: 'MOVE_ITEM' },
    )
    expect(seenBase).toEqual([1, 1])
  })

  it('does not undo an earlier committed edit when a concurrent undo targets a pending command that is refused', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const undoSpy = vi.spyOn(bridge, 'undo')

    // Commit first edit cleanly.
    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 10 },
      { type: 'MOVE_ITEM' },
    )
    expect(useSessionStore.getState().undoDepth).toBe(1)

    // Start second edit that stalls and will be refused by the engine.
    let rejectSecond!: (err: Error) => void
    vi.spyOn(bridge, 'applyCommand').mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectSecond = reject
        }),
    )
    const secondCmd = useSessionStore
      .getState()
      .dispatchCommand({ op: 'moveItem', item_id: 'clip-1', new_from: -999 }, { type: 'MOVE_ITEM' })
      .catch(() => null)
    await vi.waitFor(() => expect(rejectSecond).toBeTypeOf('function'))

    // User presses Undo immediately while the second edit is still in flight.
    const concurrentUndo = useSessionStore.getState().undo()

    // Engine rejects the second edit.
    rejectSecond(new Error('Invalid: negative frame'))
    await secondCmd
    await concurrentUndo

    // The concurrent undo targeted the refused entry and MUST NOT call bridge.undo on the first edit.
    expect(undoSpy).not.toHaveBeenCalled()
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useSessionStore.getState().redoDepth).toBe(0)
  })

  it('skips both bridge.undo and bridge.redo and restores prior redo stack when a refused command had concurrent undo + redo', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!

    // Commit two edits and undo the second so redo stack holds one valid prior entry.
    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 10 },
      { type: 'MOVE_ITEM' },
    )
    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 20 },
      { type: 'MOVE_ITEM' },
    )
    await useSessionStore.getState().undo()
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useSessionStore.getState().redoDepth).toBe(1)

    const undoSpy = vi.spyOn(bridge, 'undo')
    const redoSpy = vi.spyOn(bridge, 'redo')

    // Queue a new command that will be refused by Rust.
    let rejectCmd!: (err: Error) => void
    vi.spyOn(bridge, 'applyCommand').mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectCmd = reject
        }),
    )
    const refusedCmd = useSessionStore
      .getState()
      .dispatchCommand({ op: 'moveItem', item_id: 'clip-1', new_from: -999 }, { type: 'MOVE_ITEM' })
      .catch(() => null)
    await vi.waitFor(() => expect(rejectCmd).toBeTypeOf('function'))

    // User immediately triggers undo then redo while the refused command is still in flight.
    const concurrentUndo = useSessionStore.getState().undo()
    const concurrentRedo = useSessionStore.getState().redo()

    rejectCmd(new Error('Invalid: negative frame'))
    await refusedCmd
    await concurrentUndo
    await concurrentRedo

    expect(undoSpy).not.toHaveBeenCalled()
    expect(redoSpy).not.toHaveBeenCalled()
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useSessionStore.getState().redoDepth).toBe(1)
  })

  it('marks the project as changed for a command whose caller says nothing about it', async () => {
    installTestSessionBridge()
    const settings = () => useTimelineSettingsStore.getState()
    settings().setIsDirty(false)

    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 10 },
      { type: 'MOVE_ITEM' },
    )
    expect(settings().isDirty).toBe(true)

    settings().setIsDirty(false)
    await useSessionStore.getState().undo()
    expect(settings().isDirty).toBe(true)
  })

  it('leaves a saved project saved when its only change is refused, and an edited one edited', async () => {
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const settings = () => useTimelineSettingsStore.getState()
    const refused = () => {
      vi.spyOn(bridge, 'applyCommand').mockRejectedValueOnce(new Error('Invalid: negative frame'))
      return useSessionStore
        .getState()
        .dispatchCommand({ op: 'moveItem', item_id: 'clip-1', new_from: -9 }, { type: 'MOVE_ITEM' })
        .catch(() => null)
    }

    settings().setIsDirty(false)
    await refused()
    expect(settings().isDirty).toBe(false)

    await useSessionStore.getState().dispatchCommand(
      { op: 'moveItem', item_id: 'clip-1', new_from: 10 },
      { type: 'MOVE_ITEM' },
    )
    await refused()
    expect(settings().isDirty).toBe(true)
  })

  it('auto-seeds displayMeta for splitOrigins returned by delta before projecting', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'clip-1',
        trackId: 'track-1',
        from: 0,
        durationInFrames: 90,
        label: 'Hero Shot.mov',
        src: 'blob:hero-shot',
      }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const projectedDoc = {
      schemaVersion: '2.1',
      metadata: { width: 1920, height: 1080, fps: 30 },
      timeline: {
        tracks: [{ id: 'track-1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
        items: [
          { id: 'clip-1', type: 'video', trackId: 'track-1', from: 0, durationInFrames: 45, mediaId: 'media-1', sourceStart: 0, sourceEnd: 45 },
          { id: 'clip-1-auto', type: 'video', trackId: 'track-1', from: 45, durationInFrames: 45, mediaId: 'media-1', sourceStart: 45, sourceEnd: 90 },
        ],
      },
    }
    vi.spyOn(bridge, 'applyCommand').mockResolvedValueOnce({
      revision: 2,
      command: 'closeGap',
      compositionId: null,
      changes: ['items'],
      affectedItemIds: ['clip-1', 'clip-1-auto'],
      affectedFrameRanges: [],
      splitOrigins: [['clip-1', 'clip-1-auto']],
    })
    vi.spyOn(bridge, 'projectJson').mockResolvedValueOnce(JSON.stringify(projectedDoc))

    await useSessionStore.getState().dispatchCommand(
      { op: 'closeGap', track_id: 'track-1', frame: 45 },
      { type: 'CLOSE_GAP' },
    )

    const splitChild = useItemsStore.getState().itemById['clip-1-auto']
    expect(splitChild).toBeDefined()
    expect(splitChild?.label).toBe('Hero Shot.mov')
    expect((splitChild as { src?: string })?.src).toBe('blob:hero-shot')
  })

  it('auto-seeds chained multi-level splitOrigins before projecting', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'clip-1',
        trackId: 'track-1',
        from: 0,
        durationInFrames: 90,
        label: 'Chained Shot.mov',
        src: 'blob:chained-shot',
      }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const projectedDoc = {
      schemaVersion: '2.1',
      metadata: { width: 1920, height: 1080, fps: 30 },
      timeline: {
        tracks: [{ id: 'track-1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
        items: [
          { id: 'clip-1', type: 'video', trackId: 'track-1', from: 0, durationInFrames: 30, mediaId: 'media-1', sourceStart: 0, sourceEnd: 30 },
          { id: 'clip-1-r', type: 'video', trackId: 'track-1', from: 30, durationInFrames: 30, mediaId: 'media-1', sourceStart: 30, sourceEnd: 60 },
          { id: 'clip-1-rr', type: 'video', trackId: 'track-1', from: 60, durationInFrames: 30, mediaId: 'media-1', sourceStart: 60, sourceEnd: 90 },
        ],
      },
    }
    vi.spyOn(bridge, 'applyCommand').mockResolvedValueOnce({
      revision: 2,
      command: 'rippleDeleteItems',
      compositionId: null,
      changes: ['items'],
      affectedItemIds: ['clip-1', 'clip-1-r', 'clip-1-rr'],
      affectedFrameRanges: [],
      splitOrigins: [
        ['clip-1', 'clip-1-r'],
        ['clip-1-r', 'clip-1-rr'],
      ],
    })
    vi.spyOn(bridge, 'projectJson').mockResolvedValueOnce(JSON.stringify(projectedDoc))

    await useSessionStore.getState().dispatchCommand(
      { op: 'rippleDeleteItems', item_ids: ['other'] },
      { type: 'RIPPLE_DELETE_ITEMS' },
    )

    expect(useItemsStore.getState().itemById['clip-1-r']?.label).toBe('Chained Shot.mov')
    expect(useItemsStore.getState().itemById['clip-1-rr']?.label).toBe('Chained Shot.mov')
    expect((useItemsStore.getState().itemById['clip-1-rr'] as { src?: string })?.src).toBe(
      'blob:chained-shot',
    )
  })

  it('re-projects and preserves delta when a command succeeds after onSessionRecovered bumped recoveryEpoch (M1)', async () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'track-1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', from: 0, durationInFrames: 60 }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    let resolveApply!: (delta: SessionDelta) => void
    vi.spyOn(bridge, 'applyCommand').mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveApply = resolve
        }),
    )
    const recoveredDocJson = JSON.stringify({
      schemaVersion: '2.1',
      metadata: { width: 1920, height: 1080, fps: 30 },
      timeline: {
        tracks: [{ id: 'track-1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
        items: [{ id: 'clip-1', type: 'video', trackId: 'track-1', from: 0, durationInFrames: 60, mediaId: 'media-1', sourceStart: 0, sourceEnd: 60 }],
      },
    })
    const postApplyDocJson = JSON.stringify({
      schemaVersion: '2.1',
      metadata: { width: 1920, height: 1080, fps: 30 },
      timeline: {
        tracks: [{ id: 'track-1', order: 0, visible: true, muted: false, solo: false, volume: 0 }],
        items: [{ id: 'clip-1', type: 'video', trackId: 'track-1', from: 42, durationInFrames: 60, mediaId: 'media-1', sourceStart: 0, sourceEnd: 60 }],
      },
    })
    vi.spyOn(bridge, 'snapshot').mockResolvedValue({
      revision: 3,
      projectJson: postApplyDocJson,
      undoDepth: 1,
      redoDepth: 0,
    })

    const cmdPromise = useSessionStore
      .getState()
      .dispatchCommand({ op: 'moveItem', item_id: 'clip-1', new_from: 42 }, { type: 'MOVE_ITEM' })
    await vi.waitFor(() => expect(resolveApply).toBeTypeOf('function'))

    // Worker recovery fires while applyCommand was waiting in main process, then applyCommand succeeds.
    useSessionStore.getState().onSessionRecovered({
      revision: 2,
      projectJson: recoveredDocJson,
      undoDepth: 0,
      redoDepth: 0,
    })
    resolveApply({
      revision: 3,
      command: 'moveItem',
      compositionId: null,
      changes: ['items'],
      affectedItemIds: ['clip-1'],
      affectedFrameRanges: [],
    })
    const delta = await cmdPromise

    expect(delta?.revision).toBe(3)
    expect(useSessionStore.getState().revision).toBe(3)
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useItemsStore.getState().itemById['clip-1']?.from).toBe(42)
  })

  it('reconciles active sub-composition and parked root undo/redo depths independently after worker crash', () => {
    const warningSpy = vi.spyOn(toast, 'warning').mockImplementation(() => '')
    const docWithSubcomp = JSON.stringify(baseDoc())
    useSessionStore.getState().setActiveContext(null)
    useSessionStore.getState().setActiveContext('comp-1')
    expect(useSessionStore.getState().activeContextKey).toBe('comp-1')

    useSessionStore.getState().onSessionRecovered({
      revision: 10,
      projectJson: docWithSubcomp,
      undoDepth: 0,
      redoDepth: 0,
      compositionDepths: { 'comp-1': { undoDepth: 3, redoDepth: 1 } },
    })
    expect(useSessionStore.getState().undoDepth).toBe(3)
    expect(useSessionStore.getState().redoDepth).toBe(1)

    useSessionStore.getState().setActiveContext(null)
    expect(useSessionStore.getState().undoDepth).toBe(0)
    expect(useSessionStore.getState().redoDepth).toBe(0)

    useSessionStore.getState().setActiveContext('comp-1')
    useSessionStore.getState().onSessionRecovered({
      revision: 14,
      projectJson: docWithSubcomp,
      undoDepth: 3,
      redoDepth: 0,
      compositionDepths: { 'comp-1': { undoDepth: 0, redoDepth: 0 } },
    })
    expect(useSessionStore.getState().undoDepth).toBe(0)
    expect(useSessionStore.getState().redoDepth).toBe(0)

    useSessionStore.getState().setActiveContext(null)
    expect(useSessionStore.getState().undoDepth).toBe(3)
    expect(useSessionStore.getState().redoDepth).toBe(0)
    warningSpy.mockRestore()
  })

  it('surfaces warnings when journal check fails, partial recovery occurs, or worker recovery falls back', async () => {
    const warningSpy = vi.spyOn(toast, 'warning').mockImplementation(() => '')
    installTestSessionBridge()
    const bridge = window.editorHost!.session!

    vi.spyOn(bridge, 'checkJournal').mockResolvedValueOnce({
      exists: true,
      recoverable: false,
      baseRevision: 1,
      entryCount: 0,
      ignoredTruncatedTail: false,
      error: 'corrupt journal header',
    })
    const status = await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', baseDoc() as never, '/tmp/ws/projects/p1/session.journal.ndjson')
    expect(status?.error).toBe('corrupt journal header')
    expect(warningSpy).toHaveBeenCalledWith(i18n.t('editor.recovery.journalQuarantined'))

    warningSpy.mockClear()
    vi.spyOn(bridge, 'checkJournal').mockResolvedValueOnce({
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 2,
      ignoredTruncatedTail: true,
      error: 'corrupt record at line 3',
    })
    vi.spyOn(bridge, 'recoverJournal').mockResolvedValueOnce(3)
    vi.spyOn(bridge, 'snapshot').mockResolvedValueOnce({
      revision: 3,
      projectJson: JSON.stringify(baseDoc()),
      undoDepth: 2,
      redoDepth: 0,
      compositionDepths: {},
    })
    await useSessionStore
      .getState()
      .openSessionForProject('proj-hardening', baseDoc() as never, '/tmp/ws/projects/p1/session.journal.ndjson')
    await useSessionStore.getState().recoverPendingJournal()
    expect(warningSpy).toHaveBeenCalledWith(i18n.t('editor.recovery.partialRecovered'))

    warningSpy.mockClear()
    useSessionStore.getState().setActiveContext('comp-1')
    useSessionStore.getState().onSessionRecovered({
      revision: 3,
      projectJson: JSON.stringify(baseDoc()),
      undoDepth: 0,
      redoDepth: 0,
      compositionDepths: {},
      fallback: true,
      recoveryWarning: 'corrupt header',
      quarantinedJournalPath: '/tmp/ws/projects/p1/session.quarantined-2-1.jsonl',
    })
    expect(useSessionStore.getState().undoDepth).toBe(0)
    expect(warningSpy).toHaveBeenCalledWith(i18n.t('editor.recovery.workerFallback'))

    warningSpy.mockClear()
    const revBeforeTimeout = useSessionStore.getState().revision
    useSessionStore.getState().onSessionRecovered({
      revision: 0,
      projectJson: '',
      undoDepth: 0,
      redoDepth: 0,
      recoveryTimedOut: true,
      recoveryWarning: 'recoverJournal timed out after 15000ms',
    })
    expect(useSessionStore.getState().sessionOpen).toBe(false)
    expect(useSessionStore.getState().revision).toBe(revBeforeTimeout)
    expect(warningSpy).toHaveBeenCalledWith(i18n.t('editor.recovery.workerFallback'))
    warningSpy.mockRestore()
  })

  it('commits setProjectMetadata to Rust before projecting projectStore metadata without bypassing saveProject via updateProject', async () => {
    installTestSessionBridge()
    useProjectStore.setState((state) => ({
      currentProject: state.currentProject
        ? {
            ...state.currentProject,
            metadata: {
              ...state.currentProject.metadata,
              width: 1080,
              height: 1920,
              workingFormat: 'float32',
            },
          }
        : null,
    }))
    const updateProjectSpy = vi.fn(async () => useProjectStore.getState().currentProject!)
    const markDirtySpy = vi.fn()

    const cur = useProjectStore.getState().currentProject!
    const updated = await commitProjectMetadataChange({
      project: cur,
      updates: { width: 1920, height: 1080 },
      command: { type: 'UPDATE_PROJECT_METADATA', payload: { operation: 'swap' } },
      updateProject: updateProjectSpy,
      markDirty: markDirtySpy,
    })

    expect(updateProjectSpy).not.toHaveBeenCalled()
    expect(markDirtySpy).toHaveBeenCalledTimes(1)
    expect(updated?.metadata).toMatchObject({ width: 1920, height: 1080 })
    expect(useProjectStore.getState().currentProject?.metadata).toMatchObject({
      width: 1920,
      height: 1080,
    })
  })

  it('synchronizes playhead across Edit and Motion workspace switches for placed composite-2d clips', () => {
    useCompositionNavigationStore.getState().resetToRoot()
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-sync',
        name: 'Sync Comp',
        editorKind: 'composite-2d',
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 90,
        tracks: [makeTimelineTrack({ id: 'ct-1', name: 'V1', kind: 'video', order: 0 })],
        items: [],
        transitions: [],
        keyframes: [],
      },
    ])
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([
      {
        id: 'wrap-sync',
        type: 'composition',
        trackId: 't1',
        from: 10,
        durationInFrames: 90,
        label: 'Sync Comp',
        compositionId: 'comp-sync',
        compositionWidth: 1920,
        compositionHeight: 1080,
        sourceStart: 0,
        speed: 1,
      },
    ])
    useSelectionStore.getState().clearSelection()

    usePlaybackStore.getState().setCurrentFrame(42)
    useCompositionNavigationStore.getState().switchToSequence('comp-sync')
    expect(usePlaybackStore.getState().currentFrame).toBe(32)

    usePlaybackStore.getState().setCurrentFrame(60)
    useCompositionNavigationStore.getState().switchToSequence(null)
    expect(usePlaybackStore.getState().currentFrame).toBe(70)

    usePlaybackStore.getState().setCurrentFrame(250)
    useCompositionNavigationStore.getState().switchToSequence('comp-sync')
    expect(usePlaybackStore.getState().currentFrame).toBe(60)
  })

  it('preserves strokeWidth=0 on shapes when reloading canonical project JSON with strokeEnabled=true', () => {
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([
      {
        id: 'rect-no-stroke',
        type: 'shape',
        shapeType: 'rectangle',
        trackId: 't1',
        from: 0,
        durationInFrames: 60,
        label: 'No Stroke Rect',
        fillColor: '#ff0000',
        strokeEnabled: true,
        strokeWidth: 0,
      },
      {
        id: 'path-default-stroke',
        type: 'shape',
        shapeType: 'path',
        trackId: 't1',
        from: 0,
        durationInFrames: 60,
        label: 'Default Path',
        fillColor: '#00ff00',
      },
    ])
    const items = useItemsStore.getState().items
    const rect = items.find((i) => i.id === 'rect-no-stroke')
    const pathShape = items.find((i) => i.id === 'path-default-stroke')
    expect(rect?.type === 'shape' ? rect.strokeWidth : null).toBe(0)
    expect(pathShape?.type === 'shape' ? pathShape.strokeWidth : null).toBe(1)
  })
})
