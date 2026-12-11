import { beforeEach, describe, expect, it, vi } from 'vitest'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import {
  buildTypedCommandFromDiff,
  canonical21ToUiKeyframes,
  uiKeyframesToCanonical21,
  type SessionPatchDocLike,
} from './session-patch'
import { useItemsStore } from './items-store'
import { useSessionStore } from './session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  buildCanonicalProjectSnapshot,
  projectSessionJsonToStores,
} from './session-projection'
import { addMarker, setInPoint } from './actions/marker-actions'
import { useMarkersStore } from './markers-store'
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
import { hydrateTimelineStoresFromProject } from './timeline-persistence'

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

  it('includes RGB background in setProjectMetadata and composition_id in applyJsonPatch', () => {
    const before = baseDoc()
    const afterBg = baseDoc({
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#224466' },
    })
    const bgCmd = buildTypedCommandFromDiff('UPDATE_PROJECT_META', before, afterBg, null)
    expect(bgCmd).toEqual({
      op: 'setProjectMetadata',
      width: 1920,
      height: 1080,
      fps: 30,
      background: [0x22, 0x44, 0x66],
    })

    const afterSub = structuredClone(before)
    ;(afterSub.timeline.compositions![0]!.items![0] as Record<string, unknown>).from = 12
    const patchCmd = buildTypedCommandFromDiff('MOVE_ITEMS', before, afterSub, 'comp-1')
    expect(patchCmd?.op).toBe('applyJsonPatch')
    expect(patchCmd && 'composition_id' in patchCmd ? patchCmd.composition_id : null).toBe('comp-1')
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

    useSessionStore.getState().execute({ type: 'ADD_ITEM', payload: { itemId: 'v1' } }, () => {})
    useSessionStore.getState().execute({ type: 'REMOVE_ITEMS', payload: { ids: ['v1'] } }, () => {
      useItemsStore.getState().setItems([])
    })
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

    useSessionStore.getState().execute({ type: 'MOVE_ITEM', payload: { id: 'v1' } }, () => {
      useItemsStore.getState().setItems([{ ...clip, from: 20 }])
    })
    await useSessionStore.getState().flush()

    const undoPromise = useSessionStore.getState().undo()
    // Newer local edit fires while undo is waiting for the native worker.
    useSessionStore.getState().execute({ type: 'MOVE_ITEM', payload: { id: 'v1' } }, () => {
      useItemsStore.getState().setItems([{ ...clip, from: 45 }])
    })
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

    useSessionStore.getState().execute({ type: 'MOVE_ITEM', payload: { id: 'v1' } }, () => {
      useItemsStore.getState().setItems([{ ...clip, from: 24 }])
    })
    addMarker(15, '#ff0000', 'Mark 1')
    setInPoint(30)
    await useSessionStore.getState().flush()

    expect(useMarkersStore.getState().markers).toHaveLength(1)
    expect(useMarkersStore.getState().inPoint).toBe(30)

    await useSessionStore.getState().undo()
    expect(undoSpy).not.toHaveBeenCalled()
    expect(useMarkersStore.getState().inPoint).toBeNull()
    expect(useItemsStore.getState().itemById['v1']?.from).toBe(24)

    await useSessionStore.getState().undo()
    expect(undoSpy).not.toHaveBeenCalled()
    expect(useMarkersStore.getState().markers).toHaveLength(0)

    await useSessionStore.getState().undo()
    expect(undoSpy).toHaveBeenCalledTimes(1)

    await useSessionStore.getState().redo()
    expect(redoSpy).toHaveBeenCalledTimes(1)

    await useSessionStore.getState().redo()
    expect(redoSpy).toHaveBeenCalledTimes(1)
    expect(useMarkersStore.getState().markers).toHaveLength(1)
    expect(useMarkersStore.getState().markers[0]?.label).toBe('Mark 1')

    await useSessionStore.getState().redo()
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

  it('syncs track lock and syncLock toggles to Rust Session via typed updateTrack commands and projects them authoritatively', () => {
    const before = baseDoc()
    const afterLock = structuredClone(before)
    ;(afterLock.timeline.tracks[0] as Record<string, unknown>).locked = true
    expect(buildTypedCommandFromDiff('SET_TRACKS', before, afterLock, null)).toEqual({
      op: 'updateTrack',
      composition_id: null,
      id: 't1',
      locked: true,
    })

    const afterSyncOff = structuredClone(before)
    ;(afterSyncOff.timeline.tracks[0] as Record<string, unknown>).syncLock = false
    expect(buildTypedCommandFromDiff('SET_TRACKS', before, afterSyncOff, null)).toEqual({
      op: 'updateTrack',
      composition_id: null,
      id: 't1',
      sync_locked: false,
    })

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
})
