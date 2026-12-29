import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, HostBridge, SessionBridge, SessionDelta } from '@editor/host-bridge'
import type { AudioItem } from '@/types/timeline'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
} from '../test-helpers'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useItemsStore } from './items-store'
import { useMarkersStore } from './markers-store'
import { useCompositionsStore } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useTransitionsStore } from './transitions-store'
import { isTimelineProjectionStale, useSessionStore } from './session-store'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
} from './session-projection'
import { seedSplitRightHalves } from './display-meta-seed'
import { setTracks } from './actions/track-actions'
import { addItem, duplicateItems, moveItem, removeItems, updateItem } from './actions/item-actions'
import { addTransition, removeTransition, updateTransition } from './actions/transition-actions'
import { addMarker, setInPoint } from './actions/marker-actions'
import {
  createPreComp,
  createSequence,
  deleteCompoundClips,
  dissolvePreComp,
  renameCompoundClip,
} from './actions/composition-actions'
import { addEffect, removeEffect, updateEffect } from './actions/effect-actions'
import { addLayerStyle, removeLayerStyle, updateLayerStyle } from './actions/layer-style-actions'
import { updateItemTransform } from './actions/transform-actions'
import {
  addKeyframe,
  removeKeyframe,
  setVectorDimensionsSeparated,
  updateKeyframe,
} from './actions/keyframe-actions'
import {
  applyTextMotionEffect,
  beginTextMotionEdit,
  commitTextMotionEdit,
  removeTextMotionEffect,
} from './actions/text-motion-actions'
import {
  applyMotionModifierToItems,
  beginMotionModifierEdit,
  commitMotionModifierEdit,
  removeMotionModifierFromItems,
} from './actions/motion-modifier-actions'
import { setMotionBlur } from '@/studio/motion-blur/ui/actions'
import { addAdjustmentLayer } from '@/features/editor/utils/add-adjustment-layer'
import { commitProjectMetadataChange } from '@/features/editor/utils/project-metadata-history'
import { useKeyframesStore } from './keyframes-store'

const delta = (revision: number, command: string): SessionDelta => ({
  revision,
  command,
  compositionId: null,
  changes: ['items'],
  affectedItemIds: [],
  affectedFrameRanges: [],
})

/**
 * Items as the session writes them after an `insertEdit` of 30 frames at frame 30 that cuts a
 * linked video/audio pair (shape taken from `editor apply`): left halves keep their passthrough
 * fields, including a stale audio `sourceEnd`; right halves and new items carry none, except the
 * links the session keeps on audio items (`linked_group_id`, `split_group_ids`).
 */
const sessionItemsAfterInsert = [
  { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 30, mediaId: 'm1', sourceStart: 0, sourceEnd: 30, sourceFps: 30, sourceDuration: 300, speed: 1, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1' },
  { id: 'c1-r', type: 'video', trackId: 'v1', from: 60, durationInFrames: 60, mediaId: 'm1', sourceStart: 30, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1 },
  { id: 'n1', type: 'video', trackId: 'v1', from: 30, durationInFrames: 30, mediaId: 'm2', sourceStart: 10, sourceEnd: 40, sourceFps: 30, sourceDuration: 300, speed: 1, embeddedAudioMuted: true },
  { id: 'c1a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: 30, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1', sourceEnd: 90, sourceDuration: 300 },
  { id: 'c1a-r', type: 'audio', trackId: 'a1', from: 60, durationInFrames: 60, mediaId: 'm1', sourceStart: 30, sourceFps: 30, speed: 1, linkedGroupId: 'g-right' },
  { id: 'n1a', type: 'audio', trackId: 'a1', from: 30, durationInFrames: 30, mediaId: 'm2', sourceStart: 10, sourceFps: 30, speed: 1, linkedGroupId: 'g-new' },
]

function installBridge(applyCommand: SessionBridge['applyCommand'], items: unknown[]) {
  const doc = {
    schemaVersion: '2.1',
    metadata: { width: 256, height: 144, fps: 30 },
    timeline: {
      tracks: [
        { id: 'v1', order: 0, visible: true, muted: false, solo: false, volume: 0 },
        { id: 'a1', order: 1, visible: true, muted: false, solo: false, volume: 0 },
      ],
      items,
      transitions: [],
      keyframes: [],
    },
  }
  const bridge = {
    applyCommand,
    projectJson: async () => JSON.stringify(doc),
    onDelta: () => () => {},
  } as unknown as SessionBridge
  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }
}

beforeEach(() => {
  useCompositionNavigationStore.getState().resetToRoot()
  useSessionStore.getState().resetSession()
  useProjectStore.getState().setCurrentProject({
    id: 'proj-dispatch',
    name: 'Dispatch',
    description: '',
    createdAt: 0,
    updatedAt: 0,
    duration: 0,
    metadata: { width: 256, height: 144, fps: 30 },
  })
  useItemsStore.getState().setTracks([
    makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
  ])
  useItemsStore.getState().setItems([
    makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, mediaId: 'm1', src: 'blob:one', label: 'Clip one', linkedGroupId: 'g1', originId: 'o1', sourceEnd: 90, sourceDuration: 300 }),
    makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, mediaId: 'm1', src: 'blob:one', label: 'Clip one', linkedGroupId: 'g1', originId: 'o1', sourceStart: 0, sourceEnd: 90, sourceDuration: 300, sourceFps: 30 }),
  ])
  useSessionStore.setState({ sessionOpen: true })
})

afterEach(() => {
  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  if (g.window?.editorHost) g.window.editorHost = { ...g.window.editorHost, session: undefined }
})

describe('dispatchCommand', () => {
  it('projects the result with seeded display metadata for new items and right halves', async () => {
    const sent: EditorCommand[] = []
    installBridge(async (command) => {
      sent.push(command as EditorCommand)
      return delta(2, 'insertEdit')
    }, sessionItemsAfterInsert)
    const splitIds = { c1: 'c1-r', c1a: 'c1a-r' }
    const command: EditorCommand = {
      op: 'insertEdit',
      source: { mediaId: 'm2', kind: 'video', sourceIn: 10, sourceOut: 40, sourceFps: 30, hasAudio: true },
      record_in: 30,
      video_track_id: 'v1',
      video_item_id: 'n1',
      audio_track_id: 'a1',
      audio_item_id: 'n1a',
      split_ids: splitIds,
      linked_group_id: 'g-new',
      split_group_ids: { g1: 'g-right' },
    }
    const seed = {
      itemsById: {
        ...seedSplitRightHalves(useItemsStore.getState().items, splitIds, { g1: 'g-right' }),
        n1: { label: 'Clip two', src: 'blob:two', linkedGroupId: 'g-new', originId: 'o2' },
        n1a: { label: 'Clip two', src: 'blob:two', linkedGroupId: 'g-new', originId: 'o2', sourceDuration: 300 },
      },
    }

    await useSessionStore.getState().dispatchCommand(command, { type: 'INSERT_EDIT' }, { m2: '/media/two.mp4' }, undefined, seed)

    expect(sent).toEqual([command])
    const byId = useItemsStore.getState().itemById
    expect(byId['n1']).toMatchObject({ label: 'Clip two', src: 'blob:two', linkedGroupId: 'g-new', from: 30 })
    expect(byId['n1a']).toMatchObject({ label: 'Clip two', linkedGroupId: 'g-new', sourceEnd: 40 })
    expect(byId['c1-r']).toMatchObject({ label: 'Clip one', src: 'blob:one', linkedGroupId: 'g-right', from: 60 })
    expect(byId['c1a-r']).toMatchObject({ label: 'Clip one', linkedGroupId: 'g-right', sourceDuration: 300, sourceEnd: 90 })
    expect((byId['c1a'] as AudioItem).sourceEnd).toBe(30)
    expect(byId['c1']).toMatchObject({ linkedGroupId: 'g1', durationInFrames: 30 })
    expect(useSessionStore.getState().undoEntries.map((entry) => entry.command.type)).toEqual(['INSERT_EDIT'])

    // A later command projects the same session items again, without any seed.
    await useSessionStore.getState().dispatchCommand({ op: 'setProjectMetadata', master_bus_db: -3 }, { type: 'SET_MASTER_BUS' })
    const after = useItemsStore.getState().itemById
    expect(after['n1a']).toMatchObject({ label: 'Clip two', linkedGroupId: 'g-new', sourceDuration: 300 })
    expect(after['c1a-r']).toMatchObject({ label: 'Clip one', linkedGroupId: 'g-right', sourceDuration: 300 })
    expect(after['c1-r']).toMatchObject({ label: 'Clip one', src: 'blob:one' })
  })

  it('removes the history entry of a command the session rejects', async () => {
    installBridge(async () => {
      throw new Error('rollTrim: delta clamps to 0')
    }, [])
    const before = useItemsStore.getState().items

    await expect(
      useSessionStore
        .getState()
        .dispatchCommand({ op: 'rollTrim', left_item_id: 'c1', right_item_id: 'c2', delta: 4 }, { type: 'ROLLING_EDIT' }),
    ).rejects.toThrow('clamps to 0')

    const state = useSessionStore.getState()
    expect(state.undoEntries).toEqual([])
    expect(state.canUndo).toBe(false)
    expect(state.undoLabel).toBeNull()
    expect(useItemsStore.getState().items).toBe(before)
  })

  /** One marker as an undo step of its own, undone so the redo list holds it. */
  async function leaveOneRedoEntry() {
    useMarkersStore.getState().setMarkers([])
    useSessionStore.getState().recordUiHistory({ type: 'ADD_MARKER' }, () => useMarkersStore.getState().addMarker(10))
    await useSessionStore.getState().undo()
    expect(useSessionStore.getState().redoEntries).toHaveLength(1)
  }

  it('gives back the redo entries a rejected command cleared', async () => {
    installBridge(async () => {
      throw new Error('rollTrim: delta clamps to 0')
    }, [])
    await leaveOneRedoEntry()
    const redoEntries = useSessionStore.getState().redoEntries

    const trim = useSessionStore
      .getState()
      .dispatchCommand({ op: 'rollTrim', left_item_id: 'c1', right_item_id: 'c2', delta: 4 }, { type: 'ROLLING_EDIT' })
    expect(useSessionStore.getState().canRedo).toBe(false)
    await expect(trim).rejects.toThrow('clamps to 0')

    expect(useSessionStore.getState()).toMatchObject({ redoEntries, redoDepth: 1, canRedo: true, redoLabel: 'Markers' })
    await useSessionStore.getState().redo()
    expect(useMarkersStore.getState().markers).toHaveLength(1)
  })

  it('keeps the redo list cleared when history changed while the rejected command was in flight', async () => {
    let reject!: (err: Error) => void
    installBridge(() => new Promise((_resolve, rejectApply) => { reject = rejectApply }), [])
    await leaveOneRedoEntry()

    const trim = useSessionStore
      .getState()
      .dispatchCommand({ op: 'rollTrim', left_item_id: 'c1', right_item_id: 'c2', delta: 4 }, { type: 'ROLLING_EDIT' })
    useSessionStore.getState().recordUiHistory({ type: 'ADD_MARKER' }, () => useMarkersStore.getState().addMarker(20))
    await vi.waitFor(() => expect(reject).toBeTypeOf('function'))
    reject(new Error('rollTrim: delta clamps to 0'))
    await expect(trim).rejects.toThrow('clamps to 0')

    const state = useSessionStore.getState()
    expect(state.redoEntries).toEqual([])
    expect(state.canRedo).toBe(false)
    expect(state.undoEntries.map((entry) => entry.command.type)).toEqual(['ADD_MARKER'])
  })
})

describe('projection after commands that resolve late', () => {
  interface HeldCall {
    command: EditorCommand
    settle: () => void
  }

  /**
   * A session whose `applyCommand` waits for the test: `release()` settles the held calls in order.
   * A ripple trim on c1 shortens it to 60 frames, a rejected op throws, anything else moves c1a to 10.
   */
  function installHeldBridge() {
    let items: Array<Record<string, unknown>> = [
      { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1 },
      { id: 'c1a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1 },
    ]
    let revision = 1
    const held: HeldCall[] = []
    const applyCommand = (command: EditorCommand) =>
      new Promise<SessionDelta>((resolve, reject) => {
        held.push({
          command,
          settle: () => {
            if (command.op === 'rollTrim') {
              reject(new Error('rollTrim: delta clamps to 0'))
              return
            }
            items = items.map((item) => {
              if (command.op === 'rippleTrim') return item.id === 'c1' ? { ...item, durationInFrames: 60, sourceEnd: 60 } : item
              return item.id === 'c1a' ? { ...item, from: 10 } : item
            })
            resolve(delta(++revision, command.op))
          },
        })
      })
    const bridge = {
      applyCommand,
      projectJson: async () =>
        JSON.stringify({
          schemaVersion: '2.1',
          metadata: { width: 256, height: 144, fps: 30 },
          timeline: {
            tracks: [
              { id: 'v1', order: 0, visible: true, muted: false, solo: false, volume: 0 },
              { id: 'a1', order: 1, visible: true, muted: false, solo: false, volume: 0 },
            ],
            items,
            transitions: [],
            keyframes: [],
          },
        }),
      onDelta: () => () => {},
    } as unknown as SessionBridge
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    g.window ??= {}
    g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }
    /** Settles every held call, including calls the settled ones let through, until none is left. */
    const release = async () => {
      for (let round = 0; round < 10; round++) {
        await new Promise((resolve) => setTimeout(resolve, 0))
        const next = held.shift()
        if (!next) return
        next.settle()
      }
    }
    return { held, release }
  }

  const rippleTrim: EditorCommand = { op: 'rippleTrim', item_id: 'c1', edge: 'end', delta: -30 }
  const rejectedRoll: EditorCommand = { op: 'rollTrim', left_item_id: 'c1', right_item_id: 'c2', delta: 4 }
  const moveAudio = () =>
    useSessionStore.getState().submitTypedCommand(
      { op: 'moveItem', item_id: 'c1a', new_from: 10 },
      { type: 'MOVE_ITEM' },
      {
        optimisticApply: () => {
          useItemsStore.getState()._updateItem('c1a', { from: 10 })
        },
      },
    )
  const durationOf = (id: string) => useItemsStore.getState().itemById[id]?.durationInFrames
  const committedDuration = (id: string) =>
    (useSessionStore.getState().lastCommittedDoc?.timeline.items as Array<{ id: string; durationInFrames: number }>).find(
      (item) => item.id === id,
    )?.durationInFrames

  it('projects a trim whose own projection a store edit made while it was in flight skipped', async () => {
    const { held, release } = installHeldBridge()

    const trim = useSessionStore.getState().dispatchCommand(rippleTrim, { type: 'RIPPLE_EDIT' })
    moveAudio()
    await release()
    await trim
    await useSessionStore.getState().flush()

    expect(held).toEqual([])
    expect(durationOf('c1')).toBe(60)
    expect(useItemsStore.getState().itemById['c1a']?.from).toBe(10)
    expect(committedDuration('c1')).toBe(60)
  })

  it('projects an applied command followed by one the session rejects', async () => {
    const { release } = installHeldBridge()

    const trim = useSessionStore.getState().dispatchCommand(rippleTrim, { type: 'RIPPLE_EDIT' })
    const roll = useSessionStore.getState().dispatchCommand(rejectedRoll, { type: 'ROLLING_EDIT' })
    const rejection = roll.then(
      () => null,
      (err: Error) => err.message,
    )
    await release()
    await trim
    expect(await rejection).toContain('clamps to 0')

    expect(durationOf('c1')).toBe(60)
    expect(committedDuration('c1')).toBe(60)
    expect(useSessionStore.getState().undoEntries.map((entry) => entry.command.type)).toEqual(['RIPPLE_EDIT'])
  })

  it('waits for a transaction open when the queue drains and projects once it commits', async () => {
    const { release } = installHeldBridge()

    const trim = useSessionStore.getState().dispatchCommand(rippleTrim, { type: 'RIPPLE_EDIT' })
    moveAudio()
    const tx = useSessionStore.getState().openTransaction('test-commit')
    await release()
    await trim
    await useSessionStore.getState().flush()
    expect(durationOf('c1')).toBe(90)

    tx.commit({ type: 'MOVE_ITEM' })
    await useSessionStore.getState().flush()
    expect(durationOf('c1')).toBe(60)
    expect(committedDuration('c1')).toBe(60)
  })

  it('projects the session again after a transaction open when the queue drains rolls back', async () => {
    const { release } = installHeldBridge()

    const trim = useSessionStore.getState().dispatchCommand(rippleTrim, { type: 'RIPPLE_EDIT' })
    moveAudio()
    const tx = useSessionStore.getState().openTransaction('test-rollback')
    await release()
    await trim
    useItemsStore.getState()._updateItem('c1', { from: 5 })

    tx.rollback()
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().itemById['c1']).toMatchObject({ from: 0, durationInFrames: 60 })
  })
})

describe('Wave 2 structural actions emit typed Rust commands', () => {
  async function openSpySession() {
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 60,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 60,
        sourceDuration: 300,
        sourceFps: 30,
      }),
      makeTimelineVideoItem({
        id: 'c2',
        trackId: 'v1',
        from: 60,
        durationInFrames: 60,
        mediaId: 'm1',
        sourceStart: 60,
        sourceEnd: 120,
        sourceDuration: 300,
        sourceFps: 30,
      }),
    ])
    useTransitionsStore.getState().setTransitions([])
    useCompositionsStore.getState().setCompositions([])
    useMarkersStore.getState().setMarkers([])
    installTestSessionBridge()
    useSessionStore.getState().resetSession()
    await useSessionStore
      .getState()
      .openSessionForProject('proj-w2', buildCanonicalProjectSnapshot()!, '/journal-w2', {})
    const bridge = window.editorHost!.session!
    const sent: EditorCommand[] = []
    const origApply = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, base, media) => {
      sent.push(typeof cmd === 'string' ? (JSON.parse(cmd) as EditorCommand) : cmd)
      return origApply(cmd, base, media)
    })
    return { sent }
  }

  it('dispatches typed commands for tracks, items, transitions, compositions, and UI-only markers/renames with zero applyJsonPatch', async () => {
    const { sent } = await openSpySession()

    setTracks([
      ...useItemsStore.getState().tracks,
      makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: -1 }),
    ])
    addItem(
      makeTimelineVideoItem({
        id: 'c3',
        trackId: 'v2',
        from: 0,
        durationInFrames: 30,
        mediaId: 'm1',
      }),
    )
    updateItem('c3', { volume: -6 })
    moveItem('c3', 15)
    const dups = duplicateItems(['c3'], [{ from: 90, trackId: 'v2' }])
    expect(dups).toHaveLength(1)
    addTransition('c1', 'c2', 'crossfade', 10)
    const transitionId = useTransitionsStore.getState().transitions[0]!.id
    updateTransition(transitionId, { durationInFrames: 14 })
    removeTransition(transitionId)
    removeItems([dups[0]!.id])

    const seqId = createSequence('Scene B')
    expect(renameCompoundClip(seqId, 'Scene B Renamed')).toBe(true)
    await useSessionStore.getState().undo()
    expect(useCompositionsStore.getState().getComposition(seqId)?.name).toBe('Scene B')
    await useSessionStore.getState().redo()
    expect(useCompositionsStore.getState().getComposition(seqId)?.name).toBe('Scene B Renamed')
    deleteCompoundClips([seqId])

    addMarker(25, '#ff0000', 'Beat')
    setInPoint(10)

    await useSessionStore.getState().flush()

    const ops = sent.map((c) => c.op)
    expect(ops).not.toContain('applyJsonPatch')
    expect(ops).not.toContain('upsertItems')
    expect(ops).toEqual(
      expect.arrayContaining([
        'setTracks',
        'insertItems',
        'patchItems',
        'moveItems',
        'duplicateItems',
        'addTransition',
        'updateTransition',
        'removeTransition',
        'removeItems',
        'upsertComposition',
        'deleteComposition',
      ]),
    )
  })

  it('batches createPreComp, dissolvePreComp, and multi-action transactions into single typed batches', async () => {
    const { sent } = await openSpySession()

    const wrapper = createPreComp('Nested', ['c1'])
    expect(wrapper?.compositionId).toBeTruthy()
    await useSessionStore.getState().flush()
    expect(sent.at(-1)?.op).toBe('batch')

    expect(dissolvePreComp(wrapper!.id)).toBe(true)
    await useSessionStore.getState().flush()
    expect(sent.at(-1)?.op).toBe('batch')

    const beforeTx = sent.length
    useSessionStore.getState().runInTransaction('test-batch', { type: 'BATCH_STRUCTURAL' }, () => {
      moveItem('c2', 120)
      setTracks(
        useItemsStore
          .getState()
          .tracks.map((track) => (track.id === 'v1' ? { ...track, volume: -3 } : track)),
      )
    })
    await useSessionStore.getState().flush()

    expect(sent.slice(beforeTx)).toHaveLength(1)
    expect(sent[beforeTx]).toMatchObject({
      op: 'batch',
      commands: [
        { op: 'moveItems', moves: [{ item_id: 'c2', new_from: 120 }] },
        { op: 'setTracks' },
      ],
    })
    expect(sent.map((c) => c.op)).not.toContain('applyJsonPatch')
    expect(sent.map((c) => c.op)).not.toContain('upsertItems')
  })

  it('preserves track group/color and reverseConform metadata across real Rust-like projection and cleans on un-reverse', () => {
    useItemsStore.getState().setTracks([
      makeTimelineTrack({
        id: 'grp-1',
        name: 'Group 1',
        kind: 'video',
        order: 0,
        color: '#ffaa00',
        isGroup: true,
        isCollapsed: true,
      }),
      makeTimelineTrack({
        id: 'v1',
        name: 'V1',
        kind: 'video',
        order: 1,
        parentTrackId: 'grp-1',
      }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 30,
        isReversed: true,
        reverseConformStatus: 'ready',
        reverseConformPath: '/cache/rev.mp4',
        reverseConformLocalStart: 12,
      }),
    ])
    const meta = captureUiDisplayMeta()
    // Simulate Rust Session.to_json() which strips color/isGroup/isCollapsed/parentTrackId/reverseConform*.
    projectSessionJsonToStores(
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 256, height: 144, fps: 30 },
        timeline: {
          tracks: [
            { id: 'grp-1', order: 0, visible: true, muted: false, solo: false, volume: 0 },
            { id: 'v1', order: 1, visible: true, muted: false, solo: false, volume: 0 },
          ],
          items: [{ id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 30, mediaId: 'm1', isReversed: true }],
          transitions: [],
          keyframes: [],
        },
      }),
      meta,
    )
    const tracks = useItemsStore.getState().tracks
    expect(tracks.find((t) => t.id === 'grp-1')).toMatchObject({
      color: '#ffaa00',
      isGroup: true,
      isCollapsed: true,
    })
    expect(tracks.find((t) => t.id === 'v1')).toMatchObject({ parentTrackId: 'grp-1' })
    expect(useItemsStore.getState().itemById['c1']).toMatchObject({
      reverseConformStatus: 'ready',
      reverseConformPath: '/cache/rev.mp4',
      reverseConformLocalStart: 12,
    })
  })

  it('wraps single cross-scope commands in a batch matching active context, preserves UI undo inside transactions, and orders parent-before-child compound deletes', async () => {
    const { sent } = await openSpySession()

    // Single command targeting foreign scope must wrap in batch(cross_scope: true) on active scope.
    const beforeForeign = sent.length
    useSessionStore.getState().submitTypedCommand(
      { op: 'removeItems', composition_id: 'other-comp', item_ids: ['x1'], repair_transitions: false },
      { type: 'REMOVE_ITEMS' },
    )
    await useSessionStore.getState().flush()
    expect(sent[beforeForeign]).toMatchObject({
      op: 'batch',
      composition_id: undefined,
      cross_scope: true,
      commands: [{ op: 'removeItems', composition_id: 'other-comp', item_ids: ['x1'] }],
    })

    // Pure UI rename inside a transaction commits and supports undo/redo and rollback.
    const seqId = createSequence('Alpha')
    await useSessionStore.getState().flush()
    const renameTx = useSessionStore.getState().openTransaction('test-rename', { kind: 'sync' })
    renameCompoundClip(seqId, 'Beta')
    const txRes = renameTx.commit({ type: 'TX_RENAME' })
    expect(txRes.committed).toBe(true)
    expect(useCompositionsStore.getState().getComposition(seqId)?.name).toBe('Beta')
    await useSessionStore.getState().undo()
    expect(useCompositionsStore.getState().getComposition(seqId)?.name).toBe('Alpha')
    await useSessionStore.getState().redo()
    expect(useCompositionsStore.getState().getComposition(seqId)?.name).toBe('Beta')

    // deleteCompoundClips([childId, parentId]) deletes parent before child.
    const childId = 'comp-child'
    const parentId = 'comp-parent'
    useCompositionsStore.getState().setCompositions([
      {
        id: childId,
        name: 'Child',
        editorKind: 'sequence',
        fps: 30,
        width: 256,
        height: 144,
        durationInFrames: 30,
        tracks: [makeTimelineTrack({ id: 'ct1', name: 'V1', kind: 'video', order: 0 })],
        items: [],
        transitions: [],
        keyframes: [],
      },
      {
        id: parentId,
        name: 'Parent',
        editorKind: 'sequence',
        fps: 30,
        width: 256,
        height: 144,
        durationInFrames: 30,
        tracks: [makeTimelineTrack({ id: 'pt1', name: 'V1', kind: 'video', order: 0 })],
        items: [
          {
            id: 'ref-child',
            type: 'composition',
            compositionId: childId,
            trackId: 'pt1',
            from: 0,
            durationInFrames: 30,
            label: 'Child',
            compositionWidth: 256,
            compositionHeight: 144,
          },
        ],
        transitions: [],
        keyframes: [],
      },
    ])
    const beforeDel = sent.length
    deleteCompoundClips([childId, parentId])
    await useSessionStore.getState().flush()
    const delCmd = sent[beforeDel]
    expect(delCmd?.op).toBe('batch')
    if (delCmd?.op === 'batch') {
      const deleteIds = delCmd.commands
        .filter((c): c is Extract<EditorCommand, { op: 'deleteComposition' }> => c.op === 'deleteComposition')
        .map((c) => c.id)
      expect(deleteIds).toEqual([parentId, childId])
    }
  })

  it('dispatches typed commands for Wave 3 animation, effects, motion blur, adjustment layers, and metadata with zero applyJsonPatch', async () => {
    const sent: EditorCommand[] = []
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'clip-1', trackId: 'v1', from: 0, durationInFrames: 90 }),
      {
        id: 'text-1',
        type: 'text',
        trackId: 'v1',
        from: 90,
        durationInFrames: 60,
        label: 'Title',
        text: 'Hello',
        color: '#ffffff',
        fontSize: 48,
      },
    ])
    useKeyframesStore.getState().setKeyframes([])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const origApply = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, base, media) => {
      sent.push(cmd as EditorCommand)
      return origApply(cmd, base, media)
    })

    // Effects
    addEffect('clip-1', { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0.2 } })
    const effId = useItemsStore.getState().itemById['clip-1']!.effects![0]!.id
    updateEffect('clip-1', effId, { enabled: false })
    removeEffect('clip-1', effId)

    // Layer styles
    const styleId = addLayerStyle('clip-1', 'dropShadow')!
    updateLayerStyle('clip-1', styleId, { distance: 12 })
    removeLayerStyle('clip-1', styleId)

    // Transforms
    updateItemTransform('clip-1', { x: 25, opacity: 0.8 })

    // Keyframes
    const kfId = addKeyframe('clip-1', 'opacity', 10, 0.5, 'ease-in-out')
    updateKeyframe('clip-1', 'opacity', kfId, { value: 0.75 })
    removeKeyframe('clip-1', 'opacity', kfId)

    // Text motion + motion modifiers
    applyTextMotionEffect(['text-1'], 'in', {
      presetId: 'fade-up',
      durationFrames: 12,
      staggerFrames: 2,
      intensity: 1,
      order: 'forward',
      easing: 'ease-out',
      seed: 0,
      offsetFrames: 0,
    })
    removeTextMotionEffect(['text-1'], 'in')
    applyMotionModifierToItems([
      {
        itemId: 'clip-1',
        modifier: {
          version: 2,
          id: 'mod-1',
          type: 'sway',
          enabled: true,
          amplitude: 1,
          frequency: 1,
          phaseFrames: 0,
          seed: 0,
        },
      },
    ])
    removeMotionModifierFromItems(['clip-1'], 'sway')

    // Studio motion blur + adjustment layer + project metadata
    setMotionBlur(['clip-1'], { shutterDegrees: 180 })
    addAdjustmentLayer(undefined, 'Grade', { from: 0, durationInFrames: 30 })
    const curProject = useProjectStore.getState().currentProject!
    await commitProjectMetadataChange({
      project: curProject,
      updates: { width: 1280, height: 720, fps: 24, backgroundColor: '#112233' },
      command: { type: 'UPDATE_PROJECT_META' },
      updateProject: async (_id, data) => {
        const next = { ...curProject, metadata: { ...curProject.metadata, ...data } }
        useProjectStore.setState({ currentProject: next })
        return next
      },
      markDirty: () => {},
    })

    await useSessionStore.getState().flush()

    const flattenOps = (cmds: readonly EditorCommand[]): string[] =>
      cmds.flatMap((c) => (c.op === 'batch' ? flattenOps(c.commands) : [c.op]))
    const allOps = flattenOps(sent)

    expect(allOps.length).toBeGreaterThanOrEqual(16)
    expect(allOps).not.toContain('applyJsonPatch')
    expect(allOps).not.toContain('upsertItems')
    expect(allOps).toContain('insertItems')
    expect(allOps).toContain('addLayerStyle')
    expect(allOps).toContain('removeLayerStyle')
    expect(allOps).toContain('setItemKeyframes')
    expect(allOps).toContain('setMotionBlur')
    expect(allOps).toContain('setProjectMetadata')
  })

  it('handles Separate/Combine Dimensions undo/redo without resurrecting cleared separation after Rust projection', async () => {
    const { sent } = await openSpySession()

    const beforeSent = sent.length
    setVectorDimensionsSeparated('c1', 'position', true)
    await useSessionStore.getState().flush()
    expect(sent.slice(beforeSent).map((c) => c.op)).toEqual(['setUiMeta'])
    expect(useKeyframesStore.getState().keyframesByItemId['c1']?.separatedVectorProperties).toEqual([
      'position',
    ])

    await useSessionStore.getState().undo()
    expect(useKeyframesStore.getState().keyframesByItemId['c1']?.separatedVectorProperties ?? []).toEqual([])
    moveItem('c1', 5)
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().keyframesByItemId['c1']?.separatedVectorProperties ?? []).toEqual([])

    setVectorDimensionsSeparated('c1', 'position', true)
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().keyframesByItemId['c1']?.separatedVectorProperties).toEqual([
      'position',
    ])
    setVectorDimensionsSeparated('c1', 'position', false)
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().keyframesByItemId['c1']?.separatedVectorProperties ?? []).toEqual([])
    moveItem('c1', 10)
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().keyframesByItemId['c1']?.separatedVectorProperties ?? []).toEqual([])
  })

  it('defers projection when beginTransaction starts while bridge.projectJson is in flight', async () => {
    await openSpySession()
    const bridge = window.editorHost!.session!
    let releaseProjectJson: ((json: string) => void) | null = null
    let holdNextProjectJson = false
    const origProjectJson = bridge.projectJson.bind(bridge)
    vi.spyOn(bridge, 'projectJson').mockImplementation(async () => {
      const json = await origProjectJson()
      if (holdNextProjectJson) {
        holdNextProjectJson = false
        return await new Promise<string>((resolve) => {
          releaseProjectJson = resolve
        })
      }
      return json
    })

    holdNextProjectJson = true
    const movePromise = useSessionStore
      .getState()
      .dispatchCommand({ op: 'moveItems', moves: [{ item_id: 'c1', new_from: 10 }] })

    // Wait for applyCommand to finish and projectJson to suspend in flight.
    for (let i = 0; i < 20 && !releaseProjectJson; i += 1) {
      await Promise.resolve()
    }
    expect(releaseProjectJson).not.toBeNull()

    // User opens an interactive drag transaction while projectJson is in flight and previews from=42.
    const dragTx = useSessionStore.getState().openTransaction('test-drag')
    useItemsStore.getState()._updateItem('c1', { from: 42 })

    // Now the stale projectJson (with from=10) resolves; it MUST NOT overwrite the active drag preview.
    const docAt10 = await origProjectJson()
    releaseProjectJson!(docAt10)
    await movePromise

    expect(useItemsStore.getState().itemById['c1']?.from).toBe(42)
    expect(isTimelineProjectionStale()).toBe(true)

    dragTx.rollback()
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().itemById['c1']?.from).toBe(10)
    expect(isTimelineProjectionStale()).toBe(false)
  })

  it('skips insertItems/patchItems and undo entries on no-op commitTextMotionEdit and commitMotionModifierEdit', async () => {
    const { sent } = await openSpySession()
    const beforeDepth = useSessionStore.getState().undoDepth
    const beforeSent = sent.length

    const txText = beginTextMotionEdit()
    commitTextMotionEdit(txText, { slot: 'in', itemIds: ['c1'] })

    const txMod = beginMotionModifierEdit()
    commitMotionModifierEdit(txMod, { type: 'sway', itemIds: ['c1'] })

    await useSessionStore.getState().flush()
    expect(sent.length).toBe(beforeSent)
    expect(useSessionStore.getState().undoDepth).toBe(beforeDepth)
  })

  it('applies addEffect via setItemEffects without clobbering an in-flight split and freezes baseRevision for stale insertItems', async () => {
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        sourceDuration: 300,
        sourceFps: 30,
      }),
    ])
    useTransitionsStore.getState().setTransitions([])
    useCompositionsStore.getState().setCompositions([])
    useMarkersStore.getState().setMarkers([])
    installTestSessionBridge()
    useSessionStore.getState().resetSession()
    await useSessionStore
      .getState()
      .openSessionForProject('proj-split-fx', buildCanonicalProjectSnapshot()!, '/journal-split-fx', {})
    const bridge = window.editorHost!.session!
    const rawApply = bridge.applyCommand.bind(bridge)

    let releaseSplit: (() => void) | null = null
    let currentRev = 1
    const seenBaseRevs: Array<{ op: string; baseRevision: number | undefined }> = []
    bridge.applyCommand = vi.fn(async (cmd, baseRevision, media) => {
      const typed = (typeof cmd === 'string' ? JSON.parse(cmd) : cmd) as EditorCommand
      seenBaseRevs.push({ op: typed.op, baseRevision })
      if (baseRevision !== undefined && baseRevision !== currentRev) {
        throw new Error(`revision conflict: expected ${baseRevision}, found ${currentRev}`)
      }
      if (typed.op === 'splitItems') {
        await new Promise<void>((resolve) => {
          releaseSplit = resolve
        })
        // Simulate Rust splitting c1 (duration 100) into c1 (0..50) and c1-right (50..100).
        const splitDoc = JSON.parse(await bridge.projectJson()) as {
          timeline: { items: Array<Record<string, unknown>> }
        }
        const left = splitDoc.timeline.items.find((i) => i.id === 'c1')!
        const right = {
          ...left,
          id: 'c1-right',
          from: 50,
          durationInFrames: 50,
        }
        const delta = await rawApply(
          {
            op: 'batch',
            commands: [
              {
                op: 'patchItems',
                patches_json: JSON.stringify([{ id: 'c1', durationInFrames: 50 }]),
                repair_transitions: false,
              },
              {
                op: 'insertItems',
                items_json: JSON.stringify([right]),
                repair_transitions: false,
              },
            ],
          },
          baseRevision,
          media,
        )
        currentRev = delta.revision
        return delta
      }
      const delta = await rawApply(typed, baseRevision, media)
      currentRev = delta.revision
      return delta
    })

    // 1. Start non-optimistic split of 100-frame clip at frame 50.
    const splitPromise = useSessionStore
      .getState()
      .dispatchCommand(
        { op: 'splitItems', cuts: [{ itemId: 'c1', frame: 50, newItemId: 'c1-right' }] },
        { type: 'SPLIT_ITEM' },
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        false,
      )

    for (let i = 0; i < 20 && !releaseSplit; i += 1) {
      await Promise.resolve()
    }
    expect(releaseSplit).not.toBeNull()

    addEffect('c1', { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0.25 } })

    const staleClip = { ...useItemsStore.getState().itemById['c1']!, id: 'c-stale', durationInFrames: 100 }
    const staleInsertPromise = useSessionStore
      .getState()
      .dispatchCommand(
        {
          op: 'insertItems',
          items_json: JSON.stringify([staleClip]),
          repair_transitions: false,
        },
        { type: 'ADD_ITEM' },
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        true,
      )
      .catch((err: unknown) => err)

    releaseSplit!()
    await splitPromise
    const staleErr = await staleInsertPromise
    await useSessionStore.getState().flush()

    const effectEntry = seenBaseRevs.find((entry) => entry.op === 'setItemEffects')
    expect(effectEntry).toBeDefined()
    expect(seenBaseRevs.filter((entry) => entry.op === 'insertItems')).toEqual([
      { op: 'insertItems', baseRevision: 1 },
    ])
    expect(staleErr).toBeInstanceOf(Error)
    expect((staleErr as Error).name).toBe('RevisionConflictError')

    const leftAfter = useItemsStore.getState().itemById['c1']
    const rightAfter = useItemsStore.getState().itemById['c1-right']
    expect(leftAfter?.durationInFrames).toBe(50)
    expect(leftAfter?.effects).toHaveLength(1)
    expect(rightAfter?.from).toBe(50)
    expect(rightAfter?.durationInFrames).toBe(50)
    expect(useItemsStore.getState().itemById['c-stale']).toBeUndefined()
  })

  it('freezes insertItems baseRevision to lastProjectedRevision when queued while split projectJson() is in flight', async () => {
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        sourceDuration: 300,
        sourceFps: 30,
      }),
    ])
    useTransitionsStore.getState().setTransitions([])
    useCompositionsStore.getState().setCompositions([])
    useMarkersStore.getState().setMarkers([])
    installTestSessionBridge()
    useSessionStore.getState().resetSession()
    await useSessionStore
      .getState()
      .openSessionForProject('proj-proj-race', buildCanonicalProjectSnapshot()!, '/journal-proj-race', {})
    const bridge = window.editorHost!.session!
    const rawApply = bridge.applyCommand.bind(bridge)
    const rawProjectJson = bridge.projectJson.bind(bridge)

    let currentRev = 1
    let holdNextProjectJson = false
    let releaseProjectJson: ((json: string) => void) | null = null
    const seenBaseRevs: Array<{ op: string; baseRevision: number | undefined }> = []

    bridge.applyCommand = vi.fn(async (cmd, baseRevision, media) => {
      const typed = (typeof cmd === 'string' ? JSON.parse(cmd) : cmd) as EditorCommand
      seenBaseRevs.push({ op: typed.op, baseRevision })
      if (baseRevision !== undefined && baseRevision !== currentRev) {
        throw new Error(`revision conflict: expected ${baseRevision}, found ${currentRev}`)
      }
      if (typed.op === 'splitItems') {
        const splitDoc = JSON.parse(await rawProjectJson()) as {
          timeline: { items: Array<Record<string, unknown>> }
        }
        const left = splitDoc.timeline.items.find((i) => i.id === 'c1')!
        const right = {
          ...left,
          id: 'c1-right',
          from: 50,
          durationInFrames: 50,
        }
        const delta = await rawApply(
          {
            op: 'batch',
            commands: [
              {
                op: 'patchItems',
                patches_json: JSON.stringify([{ id: 'c1', durationInFrames: 50 }]),
                repair_transitions: false,
              },
              {
                op: 'insertItems',
                items_json: JSON.stringify([right]),
                repair_transitions: false,
              },
            ],
          },
          baseRevision,
          media,
        )
        currentRev = delta.revision
        holdNextProjectJson = true
        return delta
      }
      const delta = await rawApply(typed, baseRevision, media)
      currentRev = delta.revision
      return delta
    })

    bridge.projectJson = vi.fn(async () => {
      const json = await rawProjectJson()
      if (holdNextProjectJson) {
        holdNextProjectJson = false
        return await new Promise<string>((resolve) => {
          releaseProjectJson = resolve
        })
      }
      return json
    })

    // 1. Start splitItems: applyCommand completes (advancing lastAcceptedRevision to 2), then suspends on projectJson().
    const splitPromise = useSessionStore
      .getState()
      .dispatchCommand(
        { op: 'splitItems', cuts: [{ itemId: 'c1', frame: 50, newItemId: 'c1-right' }] },
        { type: 'SPLIT_ITEM' },
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        false,
      )

    for (let i = 0; i < 20 && !releaseProjectJson; i += 1) {
      await Promise.resolve()
    }
    expect(releaseProjectJson).not.toBeNull()
    // UI store still holds the unprojected 100f clip while lastAcceptedRevision already bumped to 2.
    expect(useItemsStore.getState().itemById['c1']?.durationInFrames).toBe(100)

    const staleClip1 = { ...useItemsStore.getState().itemById['c1']!, id: 'c-stale-1', durationInFrames: 100 }
    const staleClip2 = { ...useItemsStore.getState().itemById['c1']!, id: 'c-stale-2', durationInFrames: 100, label: 'Second stale' }
    const staleInsertPromise1 = useSessionStore
      .getState()
      .dispatchCommand(
        {
          op: 'insertItems',
          items_json: JSON.stringify([staleClip1]),
          repair_transitions: false,
        },
        { type: 'ADD_ITEM' },
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        true,
      )
      .catch((err: unknown) => err)
    const staleInsertPromise2 = useSessionStore
      .getState()
      .dispatchCommand(
        {
          op: 'insertItems',
          items_json: JSON.stringify([staleClip2]),
          repair_transitions: false,
        },
        { type: 'ADD_ITEM' },
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        true,
      )
      .catch((err: unknown) => err)

    releaseProjectJson!(await rawProjectJson())
    await splitPromise
    const [staleErr1, staleErr2] = await Promise.all([staleInsertPromise1, staleInsertPromise2])
    await useSessionStore.getState().flush()

    expect(seenBaseRevs.filter((e) => e.op === 'insertItems')).toEqual([
      { op: 'insertItems', baseRevision: 1 },
      { op: 'insertItems', baseRevision: 1 },
    ])
    expect(staleErr1).toBeInstanceOf(Error)
    expect((staleErr1 as Error).name).toBe('RevisionConflictError')
    expect(staleErr2).toBeInstanceOf(Error)
    expect((staleErr2 as Error).name).toBe('RevisionConflictError')

    expect(useItemsStore.getState().itemById['c1']?.durationInFrames).toBe(50)
    expect(useItemsStore.getState().itemById['c1-right']?.from).toBe(50)
    expect(useItemsStore.getState().itemById['c1-right']?.durationInFrames).toBe(50)
    expect(useItemsStore.getState().itemById['c-stale-1']).toBeUndefined()
    expect(useItemsStore.getState().itemById['c-stale-2']).toBeUndefined()
  })

  it('allows consecutive optimistic layer style updates (18 -> 25 during projectJson) without false revision conflicts', async () => {
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        sourceDuration: 300,
        sourceFps: 30,
      }),
    ])
    useTransitionsStore.getState().setTransitions([])
    useCompositionsStore.getState().setCompositions([])
    useMarkersStore.getState().setMarkers([])
    installTestSessionBridge()
    useSessionStore.getState().resetSession()
    await useSessionStore
      .getState()
      .openSessionForProject('proj-opt-seq', buildCanonicalProjectSnapshot()!, '/journal-opt-seq', {})
    const bridge = window.editorHost!.session!
    const rawApply = bridge.applyCommand.bind(bridge)
    const rawProjectJson = bridge.projectJson.bind(bridge)

    let currentRev = 1
    let holdFirstProjectJson = false
    let releaseFirstProjectJson: ((json: string) => void) | null = null
    bridge.applyCommand = vi.fn(async (cmd, baseRevision, media) => {
      if (baseRevision !== undefined && baseRevision !== currentRev) {
        throw new Error(`revision conflict: expected ${baseRevision}, found ${currentRev}`)
      }
      const delta = await rawApply(cmd, baseRevision, media)
      currentRev = delta.revision
      return delta
    })
    bridge.projectJson = vi.fn(async () => {
      const json = await rawProjectJson()
      if (holdFirstProjectJson) {
        holdFirstProjectJson = false
        return await new Promise<string>((resolve) => {
          releaseFirstProjectJson = resolve
        })
      }
      return json
    })

    const styleId = addLayerStyle('c1', 'dropShadow')!
    await useSessionStore.getState().flush()
    // Re-arm hold for the first updateLayerStyle's projectJson().
    holdFirstProjectJson = true

    updateLayerStyle('c1', styleId, { distance: 18 })
    for (let i = 0; i < 20 && !releaseFirstProjectJson; i += 1) {
      await Promise.resolve()
    }
    expect(releaseFirstProjectJson).not.toBeNull()

    // Second consecutive optimistic edit while the first's projectJson() is still in flight.
    updateLayerStyle('c1', styleId, { distance: 25 })
    releaseFirstProjectJson!(await rawProjectJson())
    await useSessionStore.getState().flush()

    const finalStyle = useItemsStore.getState().itemById['c1']?.layerStyles?.find((s) => s.id === styleId)
    expect(finalStyle?.distance).toBe(25)
  })

  it('rejects stale insertItems queued behind a split while openWithJournal() is still in flight', async () => {
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        sourceDuration: 300,
        sourceFps: 30,
      }),
    ])
    useTransitionsStore.getState().setTransitions([])
    useCompositionsStore.getState().setCompositions([])
    useMarkersStore.getState().setMarkers([])
    installTestSessionBridge()
    useSessionStore.getState().resetSession()
    const bridge = window.editorHost!.session!
    const rawOpen = bridge.openWithJournal.bind(bridge)
    const rawApply = bridge.applyCommand.bind(bridge)
    const rawProjectJson = bridge.projectJson.bind(bridge)

    let releaseOpen: (() => void) | null = null
    let currentRev = 1
    bridge.openWithJournal = vi.fn(async (json, jpath, media) => {
      await new Promise<void>((resolve) => {
        releaseOpen = resolve
      })
      currentRev = await rawOpen(json, jpath, media)
      return currentRev
    })
    bridge.applyCommand = vi.fn(async (cmd, baseRevision, media) => {
      const typed = (typeof cmd === 'string' ? JSON.parse(cmd) : cmd) as EditorCommand
      if (baseRevision !== undefined && baseRevision !== currentRev) {
        throw new Error(`revision conflict: expected ${baseRevision}, found ${currentRev}`)
      }
      if (typed.op === 'splitItems') {
        const splitDoc = JSON.parse(await rawProjectJson()) as {
          timeline: { items: Array<Record<string, unknown>> }
        }
        const left = splitDoc.timeline.items.find((i) => i.id === 'c1')!
        const right = { ...left, id: 'c1-right', from: 50, durationInFrames: 50 }
        const delta = await rawApply(
          {
            op: 'batch',
            commands: [
              {
                op: 'patchItems',
                patches_json: JSON.stringify([{ id: 'c1', durationInFrames: 50 }]),
                repair_transitions: false,
              },
              {
                op: 'insertItems',
                items_json: JSON.stringify([right]),
                repair_transitions: false,
              },
            ],
          },
          baseRevision,
          media,
        )
        currentRev = delta.revision
        return delta
      }
      const delta = await rawApply(typed, baseRevision, media)
      currentRev = delta.revision
      return delta
    })

    // Start opening session (openWithJournal is suspended; lastProjectedRevision is still null).
    const openPromise = useSessionStore
      .getState()
      .openSessionForProject('proj-open-race', buildCanonicalProjectSnapshot()!, '/journal-open-race', {})
    for (let i = 0; i < 20 && !releaseOpen; i += 1) {
      await Promise.resolve()
    }
    expect(releaseOpen).not.toBeNull()

    useSessionStore.getState().submitTypedCommand(
      { op: 'splitItems', cuts: [{ itemId: 'c1', frame: 50, newItemId: 'c1-right' }] },
      { type: 'SPLIT_ITEM' },
    )
    const staleClip1 = { ...useItemsStore.getState().itemById['c1']!, id: 'c-open-1', durationInFrames: 100 }
    const staleClip2 = { ...useItemsStore.getState().itemById['c1']!, id: 'c-open-2', durationInFrames: 100, label: 'Stale #2' }
    useSessionStore.getState().submitTypedCommand(
      { op: 'insertItems', items_json: JSON.stringify([staleClip1]), repair_transitions: false },
      { type: 'ADD_ITEM' },
      { optimisticApply: () => undefined },
    )
    useSessionStore.getState().submitTypedCommand(
      { op: 'insertItems', items_json: JSON.stringify([staleClip2]), repair_transitions: false },
      { type: 'ADD_ITEM' },
      { optimisticApply: () => undefined },
    )

    releaseOpen!()
    await openPromise
    await useSessionStore.getState().flush()

    expect(useItemsStore.getState().itemById['c1']?.durationInFrames).toBe(50)
    expect(useItemsStore.getState().itemById['c1-right']?.from).toBe(50)
    expect(useItemsStore.getState().itemById['c1-right']?.durationInFrames).toBe(50)
    expect(useItemsStore.getState().itemById['c-open-1']).toBeUndefined()
    expect(useItemsStore.getState().itemById['c-open-2']).toBeUndefined()
  })

  it('applies consecutive updateLayerStyle patches during split projectJson() with zero conflicts and intact geometry', async () => {
    const { updateLayerStyle } = await import('./actions/layer-style-actions')
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        layerStyles: [
          {
            id: 'style-1',
            kind: 'dropShadow',
            enabled: true,
            color: '#000000',
            secondaryColor: '#ffffff',
            opacity: 0.75,
            angle: 120,
            altitude: 30,
            distance: 5,
            size: 10,
            spread: 0,
            depth: 100,
            soften: 0,
            position: 'outside',
          },
        ],
      }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const rawApply = bridge.applyCommand.bind(bridge)
    const rawProjectJson = bridge.projectJson.bind(bridge)
    let releaseProjectJson: ((json: string) => void) | null = null
    let interceptSplitProjectJson = false
    const appliedOps: string[] = []

    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, baseRev, media) => {
      const parsed = typeof cmd === 'string' ? (JSON.parse(cmd) as EditorCommand) : cmd
      appliedOps.push(parsed.op)
      if (parsed.op === 'splitItems') {
        interceptSplitProjectJson = true
        await rawApply(
          {
            op: 'batch',
            commands: [
              {
                op: 'patchItems',
                patches_json: JSON.stringify([
                  { id: 'c1', from: 0, durationInFrames: 50, sourceEnd: 50 },
                ]),
                repair_transitions: false,
              },
              {
                op: 'insertItems',
                items_json: JSON.stringify([
                  { ...useItemsStore.getState().itemById['c1']!, id: 'c1-right', from: 50, durationInFrames: 50, sourceStart: 50, sourceEnd: 100 },
                ]),
                repair_transitions: false,
              },
            ],
          },
          baseRev,
          media,
        )
        return {
          revision: 2,
          command: 'splitItems',
          compositionId: null,
          changes: ['items'],
          affectedItemIds: ['c1', 'c1-right'],
          affectedFrameRanges: [],
        }
      }
      return rawApply(cmd, baseRev, media)
    })

    vi.spyOn(bridge, 'projectJson').mockImplementation(async () => {
      if (interceptSplitProjectJson) {
        interceptSplitProjectJson = false
        return new Promise<string>((resolve) => {
          releaseProjectJson = resolve
        })
      }
      return rawProjectJson()
    })

    const splitPromise = useSessionStore
      .getState()
      .dispatchCommand(
        { op: 'splitItems', cuts: [{ itemId: 'c1', frame: 50, newItemId: 'c1-right' }] },
        { type: 'SPLIT_ITEM' },
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        false,
      )

    for (let i = 0; i < 20 && !releaseProjectJson; i += 1) {
      await Promise.resolve()
    }
    expect(releaseProjectJson).not.toBeNull()

    // Two consecutive updateLayerStyle calls while split's projectJson() is still paused:
    // both send partial patchItems (no geometry!) and BOTH succeed cleanly on the split clip.
    updateLayerStyle('c1', 'style-1', { size: 18 })
    updateLayerStyle('c1', 'style-1', { size: 25 })

    releaseProjectJson!(await rawProjectJson())
    await splitPromise
    await useSessionStore.getState().flush()

    expect(appliedOps).toEqual(['splitItems', 'patchItems', 'patchItems'])
    const left = useItemsStore.getState().itemById['c1']
    const right = useItemsStore.getState().itemById['c1-right']
    expect(left?.durationInFrames).toBe(50)
    expect(left?.layerStyles?.[0]?.size).toBe(25)
    expect(right?.from).toBe(50)
    expect(right?.durationInFrames).toBe(50)
  })

  it('updateItem volume patch does not emit untouched speedCurve, sourceFrameOffset, or cornerPin', async () => {
    const { updateItem } = await import('./actions/item-actions')
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        speedCurve: {
          keys: [
            { frame: 0, speed: 1, ease: 'linear' },
            { frame: 50, speed: 2, ease: 'smooth' },
            { frame: 100, speed: 1, ease: 'linear' },
          ],
        },
        sourceFrameOffset: { num: 1, den: 2 },
        cornerPin: {
          topLeft: [0, 0],
          topRight: [100, 0],
          bottomRight: [100, 100],
          bottomLeft: [0, 100],
          referenceWidth: 1920,
          referenceHeight: 1080,
        },
      }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: EditorCommand[] = []
    const origApply = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, baseRev, media) => {
      const parsed = typeof cmd === 'string' ? (JSON.parse(cmd) as EditorCommand) : cmd
      sent.push(parsed)
      return origApply(cmd, baseRev, media)
    })

    updateItem('c1', { volume: -6 })
    await useSessionStore.getState().flush()

    expect(sent).toHaveLength(1)
    expect(sent[0]?.op).toBe('patchItems')
    if (sent[0]?.op === 'patchItems') {
      const patches = JSON.parse(sent[0].patches_json) as Array<Record<string, unknown>>
      expect(patches).toEqual([{ id: 'c1', volume: -6 }])
    }
  })

  it('updateItems changes several clips as one revision and one undo step', async () => {
    const { updateItems } = await import('./actions/item-actions')
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', from: 0, durationInFrames: 50, mediaId: 'm1', volume: -3 }),
      makeTimelineVideoItem({ id: 'c2', trackId: 'v1', from: 50, durationInFrames: 50, mediaId: 'm1' }),
    ])
    installTestSessionBridge()
    const session = useSessionStore.getState()
    const before = await window.editorHost!.session!.revision()
    updateItems([
      { id: 'c1', updates: { volume: -6 } },
      { id: 'c2', updates: { volume: -6 } },
      { id: 'gone', updates: { volume: -6 } },
    ])
    await session.flush()
    const volumes = () => useItemsStore.getState().items.map((item) => item.volume)
    expect(volumes()).toEqual([-6, -6])
    expect(await window.editorHost!.session!.revision()).toBe(before + 1)
  })

  it('one value for an animated and a plain clip is one revision and one undo step', async () => {
    const { applyKeyedAndStored, updateItems } = await import('./actions')
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', from: 0, durationInFrames: 50, mediaId: 'm1' }),
      makeTimelineVideoItem({ id: 'c2', trackId: 'v1', from: 50, durationInFrames: 50, mediaId: 'm1' }),
    ])
    installTestSessionBridge()
    const before = await window.editorHost!.session!.revision()
    const undoDepth = useSessionStore.getState().undoDepth
    applyKeyedAndStored(
      [{ type: 'add', itemId: 'c1', property: 'volume', frame: 10, value: -6 }],
      () => updateItems([{ id: 'c2', updates: { volume: -6 } }]),
    )
    await useSessionStore.getState().flush()
    const lanes = useKeyframesStore.getState().keyframesByItemId['c1']?.properties
    expect(lanes?.map((lane) => lane.property)).toEqual(['volume'])
    expect(useItemsStore.getState().itemById['c2']?.volume).toBe(-6)
    expect(await window.editorHost!.session!.revision()).toBe(before + 1)
    expect(useSessionStore.getState().undoDepth).toBe(undoDepth + 1)
  })

  it('updateItem clears motionBlur and speedCurve when setting isReversed and updates speedCurve on duration change', async () => {
    const { updateItem } = await import('./actions/item-actions')
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        from: 0,
        durationInFrames: 100,
        mediaId: 'm1',
        sourceStart: 0,
        sourceEnd: 100,
        motionBlur: { shutterDegrees: 180 },
        speedCurve: {
          keys: [
            { frame: 0, speed: 1, ease: 'linear' },
            { frame: 50, speed: 2, ease: 'smooth' },
            { frame: 100, speed: 1, ease: 'linear' },
          ],
        },
      }),
    ])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: EditorCommand[] = []
    const origApply = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (cmd, baseRev, media) => {
      const parsed = typeof cmd === 'string' ? (JSON.parse(cmd) as EditorCommand) : cmd
      sent.push(parsed)
      return origApply(cmd, baseRev, media)
    })

    updateItem('c1', { durationInFrames: 60 })
    updateItem('c1', { isReversed: true })
    await useSessionStore.getState().flush()

    expect(sent).toHaveLength(2)
    if (sent[0]?.op === 'patchItems') {
      const patches = JSON.parse(sent[0].patches_json) as Array<Record<string, unknown>>
      expect(patches[0]?.durationInFrames).toBe(60)
      expect(patches[0]?.speedCurve).toBeDefined()
    }
    if (sent[1]?.op === 'patchItems') {
      const patches = JSON.parse(sent[1].patches_json) as Array<Record<string, unknown>>
      expect(patches[0]?.isReversed).toBe(true)
      expect(patches[0]?.motionBlur).toBeNull()
      expect(patches[0]?.speedCurve).toBeNull()
    }
  })

  it('preserves === references for unchanged clips/tracks across incremental delta.patch edit, undo, redo, and full snapshot fallback', async () => {
    const tracks = Array.from({ length: 10 }, (_, t) => ({
      id: `t${t}`,
      name: `V${t + 1}`,
      kind: 'video' as const,
      height: 72,
      visible: true,
      muted: false,
      solo: false,
      volume: 0,
      order: t,
      items: [],
    }))
    const items = Array.from({ length: 500 }, (_, i) => ({
      id: `s${i}`,
      trackId: `t${i % 10}`,
      from: Math.floor(i / 10) * 30,
      durationInFrames: 28,
      type: 'shape' as const,
      shapeType: 'rectangle' as const,
      fillColor: '#336699',
      label: `Clip ${i}`,
      transform: { x: 0, y: 0, width: 200, height: 120, rotation: 0, opacity: 0.9 },
    }))
    const doc = {
      schemaVersion: '2.1' as const,
      revision: 1,
      id: 'p5-2-parity',
      name: 'P5.2 Parity',
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
      timeline: { tracks, items, transitions: [], keyframes: [], compositions: [], markers: [] },
    }
    let rev = 1
    let projectJsonCalls = 0
    const makePatch = (id: string) => ({
      kind: 'items' as const,
      compositionId: null,
      expectedItemCount: doc.timeline.items.length,
      items: { [id]: structuredClone(doc.timeline.items.find((it) => it.id === id)!) },
      keyframes: { [id]: null },
      separatedVectorProperties: { [id]: null },
    })
    const prevOpacities: number[] = []
    const redoOpacities: number[] = []
    let attachPatch = true

    useProjectStore.getState().setCurrentProject({
      id: doc.id,
      name: doc.name,
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { ...doc.metadata },
    })
    useSessionStore.getState().resetSession()
    const bridge = {
      openWithJournal: async () => 1,
      checkJournal: async () => ({
        exists: false,
        recoverable: false,
        baseRevision: 1,
        entryCount: 0,
        ignoredTruncatedTail: false,
      }),
      recoverJournal: async () => 1,
      discardJournal: async () => false,
      saveProject: async () => rev,
      revision: async () => rev,
      projectJson: async () => {
        projectJsonCalls += 1
        return JSON.stringify(doc)
      },
      applyCommand: async (command: EditorCommand | string) => {
        const cmd = (typeof command === 'string' ? JSON.parse(command) : command) as {
          op: string
          item_id?: string
          transform?: { opacity?: number }
        }
        rev += 1
        doc.revision = rev
        const targetId = cmd.item_id ?? 's0'
        const item = doc.timeline.items.find((it) => it.id === targetId)!
        prevOpacities.push(item.transform.opacity)
        redoOpacities.length = 0
        if (cmd.transform?.opacity !== undefined) item.transform.opacity = cmd.transform.opacity
        return {
          revision: rev,
          command: cmd.op,
          compositionId: null,
          changes: ['transforms'] as const,
          affectedItemIds: [targetId],
          affectedFrameRanges: [[0, 28]] as const,
          ...(attachPatch ? { patch: makePatch(targetId) } : {}),
        }
      },
      undo: async () => {
        rev += 1
        doc.revision = rev
        const item = doc.timeline.items[0]!
        redoOpacities.push(item.transform.opacity)
        item.transform.opacity = prevOpacities.pop() ?? 0.9
        return {
          revision: rev,
          command: 'setTransform',
          compositionId: null,
          changes: ['transforms'] as const,
          affectedItemIds: ['s0'],
          affectedFrameRanges: [[0, 28]] as const,
          ...(attachPatch ? { patch: makePatch('s0') } : {}),
        }
      },
      redo: async () => {
        rev += 1
        doc.revision = rev
        const item = doc.timeline.items[0]!
        prevOpacities.push(item.transform.opacity)
        item.transform.opacity = redoOpacities.pop() ?? 0.4
        return {
          revision: rev,
          command: 'setTransform',
          compositionId: null,
          changes: ['transforms'] as const,
          affectedItemIds: ['s0'],
          affectedFrameRanges: [[0, 28]] as const,
          ...(attachPatch ? { patch: makePatch('s0') } : {}),
        }
      },
      onDelta: () => () => {},
    }
    window.editorHost = {
      ...(window.editorHost ?? {}),
      session: bridge,
    } as unknown as NonNullable<typeof window.editorHost>

    projectSessionJsonToStores(JSON.stringify(doc), null)
    await useSessionStore
      .getState()
      .openSessionForProject(doc.id, buildCanonicalProjectSnapshot()!, '/journal-p5-2', {})
    projectJsonCalls = 0

    // 1. Incremental delta.patch fast path: edit -> undo -> redo with ZERO projectJson() fetches.
    const initialItems = [...useItemsStore.getState().items]
    const initialTracks = useItemsStore.getState().tracks
    await useSessionStore.getState().dispatchCommand(
      { op: 'setTransform', composition_id: null, item_id: 's0', transform: { opacity: 0.4 } },
      { type: 'UPDATE_TRANSFORM' },
    )
    expect(projectJsonCalls).toBe(0)
    expect(useItemsStore.getState().itemById['s0']?.transform?.opacity).toBe(0.4)
    expect(useItemsStore.getState().items[0]).not.toBe(initialItems[0])
    expect(useItemsStore.getState().tracks).toBe(initialTracks)
    for (let i = 1; i < 500; i += 1) {
      expect(useItemsStore.getState().items[i]).toBe(initialItems[i])
    }

    await useSessionStore.getState().undo()
    expect(projectJsonCalls).toBe(0)
    expect(useItemsStore.getState().itemById['s0']?.transform?.opacity).toBe(0.9)
    expect(useItemsStore.getState().tracks).toBe(initialTracks)
    for (let i = 1; i < 500; i += 1) {
      expect(useItemsStore.getState().items[i]).toBe(initialItems[i])
    }

    await useSessionStore.getState().redo()
    expect(projectJsonCalls).toBe(0)
    expect(useItemsStore.getState().itemById['s0']?.transform?.opacity).toBe(0.4)
    expect(useItemsStore.getState().tracks).toBe(initialTracks)
    for (let i = 1; i < 500; i += 1) {
      expect(useItemsStore.getState().items[i]).toBe(initialItems[i])
    }

    // Snapshot parity: incremental state must deeply match fresh full projection.
    const incrementalItems = structuredClone(useItemsStore.getState().items)
    const incrementalTracks = structuredClone(useItemsStore.getState().tracks)
    projectSessionJsonToStores(JSON.stringify(doc), useSessionStore.getState().displayMeta)
    expect(useItemsStore.getState().items).toEqual(incrementalItems)
    expect(useItemsStore.getState().tracks).toEqual(incrementalTracks)

    // 2. Fallback full-JSON path (no delta.patch) also preserves unchanged === refs.
    attachPatch = false
    const beforeFallbackItems = [...useItemsStore.getState().items]
    const beforeFallbackTracks = useItemsStore.getState().tracks
    await useSessionStore.getState().dispatchCommand(
      { op: 'setTransform', composition_id: null, item_id: 's0', transform: { opacity: 0.25 } },
      { type: 'UPDATE_TRANSFORM' },
    )
    expect(projectJsonCalls).toBe(1)
    expect(useItemsStore.getState().itemById['s0']?.transform?.opacity).toBe(0.25)
    expect(useItemsStore.getState().tracks).toBe(beforeFallbackTracks)
    for (let i = 1; i < 500; i += 1) {
      expect(useItemsStore.getState().items[i]).toBe(beforeFallbackItems[i])
    }
  })

  it('incremental delta.patch sanitizes in/out points, updates separatedVectorProperties in lastCommittedDoc, syncs transcriptCaptions & audio sourceDuration, and merges uiCompanion displayMeta', async () => {
    const doc = {
      schemaVersion: '2.1' as const,
      revision: 1,
      id: 'p5-2-invariants',
      name: 'P5.2 Invariants',
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
      timeline: {
        tracks: [
          { id: 'v1', name: 'V1', kind: 'video' as const, height: 72, visible: true, muted: false, solo: false, volume: 0, order: 0, items: [] },
          { id: 'a1', name: 'A1', kind: 'audio' as const, height: 72, visible: true, muted: false, solo: false, volume: 0, order: 1, items: [] },
        ],
        items: [
          {
            id: 'v0',
            type: 'video' as const,
            trackId: 'v1',
            from: 0,
            durationInFrames: 600,
            mediaId: 'm1',
            sourceStart: 0,
            sourceEnd: 600,
            sourceFps: 30,
            sourceDuration: 600,
            speed: 1,
            label: 'Hero Video',
            transform: { x: 0, y: 0, width: 1920, height: 1080, rotation: 0, opacity: 1 },
          },
          {
            id: 'a0',
            type: 'audio' as const,
            trackId: 'a1',
            from: 0,
            durationInFrames: 300,
            mediaId: 'm2',
            sourceStart: 0,
            sourceFps: 30,
            sourceDuration: 300,
            speed: 1,
            label: 'Bed Audio',
          },
        ] as Array<Record<string, unknown>>,
        transitions: [],
        keyframes: [],
        compositions: [],
        markers: [],
        inPoint: 100,
        outPoint: 580,
      },
    }
    let rev = 1
    let projectJsonCalls = 0
    let queuedPatch: SessionDelta['patch'] | null = null
    let queuedUndoPatch: SessionDelta['patch'] | null = null
    let queuedRedoPatch: SessionDelta['patch'] | null = null

    useProjectStore.getState().setCurrentProject({
      id: doc.id,
      name: doc.name,
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { ...doc.metadata },
    })
    useSessionStore.getState().resetSession()
    const bridge = {
      openWithJournal: async () => 1,
      checkJournal: async () => ({
        exists: false,
        recoverable: false,
        baseRevision: 1,
        entryCount: 0,
        ignoredTruncatedTail: false,
      }),
      recoverJournal: async () => 1,
      discardJournal: async () => false,
      saveProject: async () => rev,
      revision: async () => rev,
      projectJson: async () => {
        projectJsonCalls += 1
        return JSON.stringify(doc)
      },
      applyCommand: async (command: EditorCommand | string) => {
        const cmd = (typeof command === 'string' ? JSON.parse(command) : command) as { op: string }
        rev += 1
        doc.revision = rev
        const patch = queuedPatch
        queuedPatch = null
        return {
          revision: rev,
          command: cmd.op,
          compositionId: null,
          changes: ['items', 'keyframes'] as const,
          affectedItemIds: Object.keys(patch?.items ?? {}),
          affectedFrameRanges: [[0, 600]] as const,
          ...(patch ? { patch } : {}),
        }
      },
      undo: async () => {
        rev += 1
        doc.revision = rev
        return {
          revision: rev,
          command: 'setTransform',
          compositionId: null,
          changes: ['transforms'] as const,
          affectedItemIds: ['v0'],
          affectedFrameRanges: [[0, 360]] as const,
          ...(queuedUndoPatch ? { patch: queuedUndoPatch } : {}),
        }
      },
      redo: async () => {
        rev += 1
        doc.revision = rev
        return {
          revision: rev,
          command: 'setTransform',
          compositionId: null,
          changes: ['transforms'] as const,
          affectedItemIds: ['v0'],
          affectedFrameRanges: [[0, 360]] as const,
          ...(queuedRedoPatch ? { patch: queuedRedoPatch } : {}),
        }
      },
      onDelta: () => () => {},
    }
    window.editorHost = {
      ...(window.editorHost ?? {}),
      session: bridge,
    } as unknown as NonNullable<typeof window.editorHost>

    projectSessionJsonToStores(JSON.stringify(doc), null)
    await useSessionStore
      .getState()
      .openSessionForProject(doc.id, buildCanonicalProjectSnapshot()!, '/journal-p5-inv', {})
    projectJsonCalls = 0
    expect(useMarkersStore.getState().outPoint).toBe(580)

    // 1. Shortening v0 timing clamps outPoint via sanitizeInOutPoints.
    const shortenedV0 = { ...doc.timeline.items[0]!, durationInFrames: 360, sourceEnd: 360 }
    queuedPatch = {
      kind: 'items',
      compositionId: null,
      expectedItemCount: 2,
      items: { v0: shortenedV0 },
      keyframes: { v0: null },
      separatedVectorProperties: { v0: null },
    }
    await useSessionStore.getState().dispatchCommand(
      { op: 'trimItem', item_id: 'v0', new_from: 0, new_duration: 360, source_start_delta: 0 },
      { type: 'TRIM_ITEM' },
    )
    expect(projectJsonCalls).toBe(0)
    expect(useMarkersStore.getState().outPoint).toBe(360)
    expect(useSessionStore.getState().lastCommittedDoc?.timeline.outPoint).toBe(360)
    expect(useSessionStore.getState().displayMeta?.outPoint).toBe(360)

    // 2. Setting and clearing separatedVectorProperties updates lastCommittedDoc & displayMeta.
    queuedPatch = {
      kind: 'items',
      compositionId: null,
      expectedItemCount: 2,
      items: { v0: shortenedV0 },
      keyframes: { v0: null },
      separatedVectorProperties: { v0: ['position'] },
    }
    await useSessionStore.getState().dispatchCommand(
      { op: 'setItemKeyframes', item_id: 'v0', keyframes_json: null },
      { type: 'SEPARATE_DIMENSIONS' },
    )
    expect(useSessionStore.getState().lastCommittedDoc?.timeline.separatedVectorProperties).toEqual({
      v0: ['position'],
    })
    expect(useSessionStore.getState().displayMeta?.separatedVectorPropertiesByItemId).toEqual({
      v0: ['position'],
    })

    queuedPatch = {
      kind: 'items',
      compositionId: null,
      expectedItemCount: 2,
      items: { v0: shortenedV0 },
      keyframes: { v0: null },
      separatedVectorProperties: { v0: null },
    }
    await useSessionStore.getState().dispatchCommand(
      { op: 'setItemKeyframes', item_id: 'v0', keyframes_json: null },
      { type: 'COMBINE_DIMENSIONS' },
    )
    expect(useSessionStore.getState().lastCommittedDoc?.timeline.separatedVectorProperties).toBeUndefined()

    // 3. transcriptCaptions and audio sourceDuration sync into displayMeta.itemsById.
    const captions = [{ id: 'cap-1', startFrame: 0, endFrame: 60, text: 'Hello' }]
    const captionedV0 = { ...shortenedV0, transcriptCaptions: captions }
    const updatedA0 = { ...doc.timeline.items[1]!, sourceDuration: 450 }
    queuedPatch = {
      kind: 'items',
      compositionId: null,
      expectedItemCount: 2,
      items: { v0: captionedV0, a0: updatedA0 },
      keyframes: { v0: null, a0: null },
      separatedVectorProperties: { v0: null, a0: null },
    }
    await useSessionStore.getState().dispatchCommand(
      { op: 'patchItems', patches_json: '[]', repair_transitions: false },
      { type: 'UPDATE_ITEM' },
    )
    expect(
      (useSessionStore.getState().displayMeta?.itemsById['v0'] as { transcriptCaptions?: unknown })
        ?.transcriptCaptions,
    ).toEqual(captions)
    expect(
      (useSessionStore.getState().displayMeta?.itemsById['a0'] as AudioItem | undefined)
        ?.sourceDuration,
    ).toBe(450)

    // 4. uiCompanion markers/inOut stay synced in displayMeta across dispatch, undo, and redo.
    const dimmedV0 = {
      ...captionedV0,
      transform: { x: 0, y: 0, width: 1920, height: 1080, rotation: 0, opacity: 0.6 },
    }
    queuedPatch = {
      kind: 'items',
      compositionId: null,
      expectedItemCount: 2,
      items: { v0: dimmedV0 },
      keyframes: { v0: null },
      separatedVectorProperties: { v0: null },
    }
    queuedUndoPatch = {
      kind: 'items',
      compositionId: null,
      expectedItemCount: 2,
      items: { v0: captionedV0 },
      keyframes: { v0: null },
      separatedVectorProperties: { v0: null },
    }
    queuedRedoPatch = queuedPatch

    await useSessionStore.getState().dispatchCommand(
      { op: 'setTransform', item_id: 'v0', transform: { opacity: 0.6 } },
      { type: 'UPDATE_TRANSFORM' },
      undefined,
      undefined,
      undefined,
      () => {
        useMarkersStore.getState().addMarker(42, '#ff0000', 'Companion Beat')
      },
    )
    expect(useMarkersStore.getState().markers.some((m) => m.label === 'Companion Beat')).toBe(true)
    expect(
      useSessionStore.getState().displayMeta?.markers.some((m) => m.label === 'Companion Beat'),
    ).toBe(true)

    await useSessionStore.getState().undo()
    expect(useMarkersStore.getState().markers.some((m) => m.label === 'Companion Beat')).toBe(false)
    expect(
      useSessionStore.getState().displayMeta?.markers.some((m) => m.label === 'Companion Beat'),
    ).toBe(false)

    await useSessionStore.getState().redo()
    expect(useMarkersStore.getState().markers.some((m) => m.label === 'Companion Beat')).toBe(true)
    expect(
      useSessionStore.getState().displayMeta?.markers.some((m) => m.label === 'Companion Beat'),
    ).toBe(true)
    expect(projectJsonCalls).toBe(0)
  })
})
