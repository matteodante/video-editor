import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, HostBridge, SessionBridge, SessionDelta } from '@editor/host-bridge'
import type { AudioItem } from '@/types/timeline'
import { makeTimelineAudioItem, makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useItemsStore } from './items-store'
import { useMarkersStore } from './markers-store'
import { useSessionStore } from './session-store'
import { seedSplitRightHalves } from './display-meta-seed'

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
    useSessionStore.getState().execute({ type: 'ADD_MARKER' }, () => useMarkersStore.getState().addMarker(10))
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

    expect(useSessionStore.getState()).toMatchObject({ redoEntries, redoDepth: 1, canRedo: true, redoLabel: 'Add Marker' })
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
    useSessionStore.getState().execute({ type: 'ADD_MARKER' }, () => useMarkersStore.getState().addMarker(20))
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
    useSessionStore.getState().execute({ type: 'MOVE_ITEM' }, () => {
      useItemsStore.getState()._updateItem('c1a', { from: 10 })
    })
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
    useSessionStore.getState().beginTransaction()
    await release()
    await trim
    await useSessionStore.getState().flush()
    expect(durationOf('c1')).toBe(90)

    useSessionStore.getState().commitTransaction({ type: 'MOVE_ITEM' })
    await useSessionStore.getState().flush()
    expect(durationOf('c1')).toBe(60)
    expect(committedDuration('c1')).toBe(60)
  })

  it('projects the session again after a transaction open when the queue drains rolls back', async () => {
    const { release } = installHeldBridge()

    const trim = useSessionStore.getState().dispatchCommand(rippleTrim, { type: 'RIPPLE_EDIT' })
    moveAudio()
    useSessionStore.getState().beginTransaction()
    await release()
    await trim
    useItemsStore.getState()._updateItem('c1', { from: 5 })

    useSessionStore.getState().rollbackTransaction()
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().itemById['c1']).toMatchObject({ from: 0, durationInFrames: 60 })
  })
})
