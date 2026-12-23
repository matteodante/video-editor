import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('sonner', () => ({ toast: { warning: vi.fn(), error: vi.fn(), success: vi.fn() } }))

import { toast } from 'sonner'
import type { EditorCommand, HostBridge, SessionBridge, SessionDelta } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import type { TextItem } from '@/types/timeline'
import type { Transition, TransitionBreakage } from '@/types/transition'
import { onDomainEvent } from '@/shared/utils/domain-events'
import { i18nReady } from '@/i18n'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useSelectionStore } from '@/shared/state/selection'
import { useEditorStore } from '@/shared/state/editor'
import { makeTimelineAudioItem, makeTimelineTrack, makeTimelineVideoItem } from '../../../test-helpers'
import { useItemsStore } from '../../items-store'
import { useSessionStore } from '../../session-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useTransitionsStore } from '../../transitions-store'
import {
  rippleTrimItem,
  slideItem,
  slipItem,
  trimItemBreakingTransition,
  trimItemEnd,
  trimItemStart,
} from './trim-actions'
import { splitAllItemsAtFrame, splitItem, splitItemAtFrames } from './split-actions'
import { getTrimPreviewItems } from '../../../utils/linked-items'
import { removeItems } from '../item-move-delete-actions'

const sessionTracks = [
  { id: 'v1', order: 0, visible: true, muted: false, solo: false, volume: 0 },
  { id: 'a1', order: 1, visible: true, muted: false, solo: false, volume: 0 },
  { id: 'v2', order: 2, visible: true, muted: false, solo: false, volume: 0 },
]

/**
 * Items as `editor apply` writes them after the ripple below: c1 and its audio lose 30 frames,
 * and the title on sync-locked V2 is cut at frame 90, its right half pulled back to frame 60.
 */
function sessionItemsAfterRipple(rightHalfId: string): unknown[] {
  return [
    { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 60, mediaId: 'm1', sourceStart: 0, sourceEnd: 60, sourceFps: 30, sourceDuration: 300, speed: 1 },
    { id: 'c1a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: 60, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1, sourceEnd: 90, sourceDuration: 300 },
    { id: 't1', type: 'text', trackId: 'v2', from: 0, durationInFrames: 60, text: 't1' },
    { id: rightHalfId, type: 'text', trackId: 'v2', from: 60, durationInFrames: 10, text: 't1' },
  ]
}

function installBridge(
  applyCommand: (command: EditorCommand) => {
    revision: number
    items: unknown[]
    affected: string[]
    transitionBreakages?: SessionDelta['transitionBreakages']
  },
): EditorCommand[] {
  const sent: EditorCommand[] = []
  let items: unknown[] = []
  const bridge = {
    applyCommand: async (command: EditorCommand) => {
      sent.push(command)
      const result = applyCommand(command)
      items = result.items
      return {
        revision: result.revision,
        command: command.op,
        compositionId: null,
        changes: ['items'],
        affectedItemIds: result.affected,
        affectedFrameRanges: [],
        ...(result.transitionBreakages ? { transitionBreakages: result.transitionBreakages } : {}),
      }
    },
    projectJson: async () =>
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 256, height: 144, fps: 30 },
        timeline: { tracks: sessionTracks, items, transitions: [], keyframes: [] },
      }),
    onDelta: () => () => {},
  } as unknown as SessionBridge
  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }
  return sent
}

describe('trim actions dispatch session commands', () => {
  beforeAll(async () => {
    await i18nReady
  })

  beforeEach(() => {
    vi.mocked(toast.warning).mockClear()
    useMediaLibraryStore.setState({ mediaById: {} })
    useSessionStore.getState().resetSession()
    useProjectStore.getState().setCurrentProject({
      id: 'proj-trim',
      name: 'Trim',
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
      makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: 2 }),
    ])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      { id: 't1', type: 'text', trackId: 'v2', from: 0, durationInFrames: 100, label: 'Lower third', text: 't1' } as TextItem,
    ])
    useSessionStore.setState({ sessionOpen: true })
  })

  afterEach(() => {
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    if (g.window?.editorHost) g.window.editorHost = { ...g.window.editorHost, session: undefined }
    useTransitionsStore.getState().setTransitions([])
  })

  it('commits a ripple as one rippleTrim and projects the cut title with its display metadata', async () => {
    const sent = installBridge((command) => {
      const rightHalfId = (command as { split_ids: Record<string, string> }).split_ids.t1!
      return { revision: 2, items: sessionItemsAfterRipple(rightHalfId), affected: ['c1', 'c1a', 't1', rightHalfId] }
    })

    await rippleTrimItem('c1', 'end', -30)

    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'rippleTrim',
      item_id: 'c1',
      edge: 'end',
      delta: -30,
      linked_item_ids: ['c1a'],
      sync_locked_track_ids: ['v2'],
      locked_track_ids: [],
      media_durations: { m1: 300 },
    })
    const rightHalfId = (sent[0] as { split_ids: Record<string, string> }).split_ids.t1!
    const byId = useItemsStore.getState().itemById
    expect(byId['c1']).toMatchObject({ durationInFrames: 60, label: 'clip.mp4' })
    expect(byId[rightHalfId]).toMatchObject({ from: 60, durationInFrames: 10, label: 'Lower third' })
    expect(useSessionStore.getState().undoEntries.map((entry) => entry.command)).toEqual([
      { type: 'RIPPLE_EDIT', payload: { id: 'c1', handle: 'end', trimDelta: -30 } },
    ])
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
  })

  it('reports the transitions the trim removed with the session\'s reasons and the transitions as they were', async () => {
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
    installBridge((command) => {
      const rightHalfId = (command as { split_ids: Record<string, string> }).split_ids.t1!
      return {
        revision: 2,
        items: sessionItemsAfterRipple(rightHalfId),
        affected: ['c1'],
        transitionBreakages: [{
          transitionId: 'x1',
          reason: 'not_adjacent',
          message: 'Transition removed: clips no longer meet at the cut',
          affectedClipIds: ['c1', 'c2'],
        }],
      }
    })
    const reported: TransitionBreakage[][] = []
    const stop = onDomainEvent('timeline.transitionBreakagesDetected', ({ breakages }) => {
      reported.push(breakages)
    })

    await rippleTrimItem('c1', 'end', -30)
    stop()

    expect(reported).toEqual([[{ ...{
        transitionId: 'x1',
        reason: 'not_adjacent',
        message: 'Transition removed: clips no longer meet at the cut',
        affectedClipIds: ['c1', 'c2'],
      }, transition: crossfade }]])
    expect(useTransitionsStore.getState().transitions).toEqual([])
  })

  it('tells the user when the session refuses a trim and keeps no undo step', async () => {
    installBridge(() => {
      throw new Error('slipTrim: delta -5 has no room')
    })
    const before = useItemsStore.getState().items

    await expect(slipItem('c1', -5)).resolves.toBeUndefined()

    expect(toast.warning).toHaveBeenCalledWith("Couldn't apply the slip edit")
    expect(useSessionStore.getState().undoEntries).toEqual([])
    expect(useItemsStore.getState().items).toBe(before)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
  })

  it('reads the media length from the library, in the source frames the session counts', async () => {
    useMediaLibraryStore.setState({
      mediaById: {
        m2: { id: 'm2', fileName: 'two.mp4', mimeType: 'video/mp4', duration: 10, fps: 25 } as MediaMetadata,
        m3: { id: 'm3', fileName: 'three.wav', mimeType: 'audio/wav', duration: 10, fps: 25 } as MediaMetadata,
      },
    })
    const items = [
      makeTimelineVideoItem({ id: 'c2', trackId: 'v1', durationInFrames: 60, mediaId: 'm2', sourceStart: 40, sourceEnd: 90, sourceFps: 25, sourceDuration: undefined, linkedGroupId: 'g2' }),
      makeTimelineAudioItem({ id: 'c2a', trackId: 'a1', durationInFrames: 60, mediaId: 'm2', sourceStart: 40, sourceEnd: 90, sourceFps: 25, sourceDuration: undefined, linkedGroupId: 'g2' }),
      makeTimelineAudioItem({ id: 'music', trackId: 'a1', from: 60, durationInFrames: 60, mediaId: 'm3', sourceStart: 0, sourceEnd: 60, sourceFps: undefined, sourceDuration: undefined }),
    ]
    useItemsStore.getState().setItems(items)
    const sent = installBridge(() => ({ revision: 2, items, affected: [] }))

    await slipItem('c2', 20)
    await slipItem('music', 20)

    // Ten seconds at the clips' own 25 fps; at the 30 fps timeline rate for an item without one.
    expect(sent[0]).toMatchObject({ item_id: 'c2', linked_item_ids: ['c2a'], media_durations: { m2: 250 } })
    expect(sent[1]).toMatchObject({ item_id: 'music', linked_selection: false, media_durations: { m3: 300 } })
  })

  it('sends nothing for a zero delta', async () => {
    const sent = installBridge(() => ({ revision: 2, items: [], affected: [] }))

    await slideItem('c1', 0)

    expect(sent).toEqual([])
    expect(useSessionStore.getState().undoEntries).toEqual([])
  })

  it('dispatches trimItemStart, trimItemEnd, and trimItemBreakingTransition as authoritative Rust edgeTrim commands', async () => {
    const cap: TextItem = {
      id: 'cap-1',
      type: 'text',
      trackId: 'v2',
      from: 0,
      durationInFrames: 90,
      label: 'Caption',
      text: 'Hello',
      color: '#ffffff',
      captionSource: { type: 'transcript', clipId: 'c1', mediaId: 'm1' },
    }
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'c1',
        trackId: 'v1',
        durationInFrames: 90,
        mediaId: 'm1',
        sourceEnd: 90,
        sourceDuration: 300,
        linkedGroupId: 'g1',
      }),
      makeTimelineAudioItem({
        id: 'c1a',
        trackId: 'a1',
        durationInFrames: 90,
        mediaId: 'm1',
        sourceEnd: 90,
        sourceDuration: 300,
        linkedGroupId: 'g1',
      }),
      cap,
    ])
    const sent = installBridge(() => ({
      revision: 2,
      items: [
        { id: 'c1', type: 'video', trackId: 'v1', from: 10, durationInFrames: 80, mediaId: 'm1', sourceStart: 10, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1, linkedGroupId: 'g1' },
        { id: 'c1a', type: 'audio', trackId: 'a1', from: 10, durationInFrames: 80, mediaId: 'm1', sourceStart: 10, sourceFps: 30, speed: 1, linkedGroupId: 'g1' },
        { id: 'cap-1', type: 'text', trackId: 'v2', from: 10, durationInFrames: 80, text: 'Hello' },
      ],
      affected: ['c1', 'c1a', 'cap-1'],
    }))

    await trimItemStart('c1', 10)
    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'edgeTrim',
      item_id: 'c1',
      edge: 'start',
      delta: 10,
      linked_item_ids: ['c1a'],
      attached_captions: [{ captionId: 'cap-1', clipId: 'c1' }],
      media_durations: { m1: 300 },
    })

    await trimItemEnd('c1', -5, { itemIds: ['c1'] })
    expect(sent[1]).toMatchObject({
      op: 'edgeTrim',
      item_id: 'c1',
      edge: 'end',
      delta: -5,
      linked_item_ids: [],
    })

    await trimItemBreakingTransition('c1', 'end', -5, ['x1'], { itemIds: ['c1'] })
    expect(sent[2]).toMatchObject({
      op: 'edgeTrim',
      item_id: 'c1',
      edge: 'end',
      delta: -5,
      break_transition_ids: ['x1'],
    })
  })

  it('keeps locked audio safe on direct delete and when its video is deleted', async () => {
    const { items, tracks } = useItemsStore.getState()
    useItemsStore.getState().setTracks(tracks.map((track) => ({ ...track, locked: track.id === 'a1' })))
    const sent = installBridge(() => ({ revision: 2, items: items.filter((item) => item.id !== 'c1'), affected: ['c1'] }))
    removeItems(['c1a'])
    await useSessionStore.getState().flush()
    expect(sent).toHaveLength(0)
    removeItems(['c1'])
    expect(useItemsStore.getState().itemById.c1a).toBeDefined()
    await useSessionStore.getState().flush()
    expect(sent).toMatchObject([{ op: 'removeItems', item_ids: ['c1'] }])
    expect(useItemsStore.getState().itemById.c1a).toBeDefined()
  })

  it('never sends a razor snap outside the clicked clip to an unrelated neighbour', async () => {
    const items = [
      makeTimelineVideoItem({ id: 'target', trackId: 'v1', from: 0, durationInFrames: 30 }),
      makeTimelineVideoItem({ id: 'other', trackId: 'v1', from: 30, durationInFrames: 30 }),
    ]
    useItemsStore.getState().setItems(items)
    const sent = installBridge(() => ({ revision: 2, items, affected: [] }))
    await expect(splitItem('target', 31)).resolves.toBeNull()
    expect(sent).toHaveLength(0)
  })

  it('cuts the exposed section of a linked clip when its audio starts later', async () => {
    const items = [
      makeTimelineVideoItem({ id: 'video', trackId: 'v1', from: 0, durationInFrames: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'audio', trackId: 'a1', from: 30, durationInFrames: 60, linkedGroupId: 'g' }),
    ]
    useItemsStore.getState().setItems(items)
    const sent = installBridge(() => ({ revision: 2, items, affected: [] }))
    await splitItem('video', 15)
    expect(sent[0]).toMatchObject({ op: 'splitItems', cuts: [{ itemId: 'video', frame: 15 }] })
  })

  it('keeps locked audio out of the slide preview and the committed slide', async () => {
    const { items, tracks } = useItemsStore.getState()
    expect(getTrimPreviewItems(items, 'c1').map((item) => item.id)).toEqual(['c1', 'c1a'])
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'group', name: 'Group', order: 3, isGroup: true, locked: true }),
      ...tracks.map((track) => track.id === 'a1' ? { ...track, parentTrackId: 'group' } : track),
    ])
    expect(getTrimPreviewItems(items, 'c1').map((item) => item.id)).toEqual(['c1'])
    const sent = installBridge(() => ({ revision: 2, items, affected: [] }))
    await slideItem('c1', 10)
    expect(sent[0]).toMatchObject({ op: 'slideTrim', linked_selection: false, locked_track_ids: ['a1'] })
  })

  it('cuts scenes before, inside and after linked audio in a single edit', async () => {
    const items = [
      makeTimelineVideoItem({ id: 'v', trackId: 'v1', from: 0, durationInFrames: 90, linkedGroupId: 'g' }),
      makeTimelineAudioItem({ id: 'a', trackId: 'a1', from: 30, durationInFrames: 40, linkedGroupId: 'g' }),
    ]
    useItemsStore.getState().setItems(items)
    const sent = installBridge(() => ({ revision: 2, items, affected: [] }))
    await expect(splitItemAtFrames('v', [15, 50, 80, 90, 50])).resolves.toBe(3)
    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({ op: 'splitItems', cuts: [
      { itemId: 'v', frame: 80 }, { itemId: 'v', frame: 50 },
      { itemId: 'a', frame: 50 }, { itemId: 'v', frame: 15 },
    ] })
  })

  it.each(['single', 'all', 'multi'])('respects inherited track locks in %s blade edits', async (mode) => {
    const { items, tracks } = useItemsStore.getState()
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'group', name: 'Group', order: 3, isGroup: true, locked: true }),
      ...tracks.map((track) => track.id === 'v1' ? track : { ...track, parentTrackId: 'group' }),
    ])
    const sent = installBridge(() => ({ revision: 2, items, affected: [] }))
    await expect(splitItemAtFrames('c1a', [5])).resolves.toBe(0)
    if (mode === 'single') await splitItem('c1', 10)
    else if (mode === 'all') await splitAllItemsAtFrame(10)
    else await splitItemAtFrames('c1', [10])
    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'splitItems', locked_track_ids: ['a1', 'v2'], cuts: [{ itemId: 'c1', frame: 10 }],
    })
  })

  it('cuts every unlocked item with split all even when linked selection is off', async () => {
    const linkedSelectionEnabled = useEditorStore.getState().linkedSelectionEnabled
    useEditorStore.setState({ linkedSelectionEnabled: false })
    try {
      const sent = installBridge(() => ({ revision: 2, items: [], affected: [] }))
      useSelectionStore.getState().clearSelection()
      await splitAllItemsAtFrame(45)
      expect(sent).toHaveLength(1)
      const command = sent[0]
      if (command?.op !== 'splitItems') throw new Error('Expected splitItems')
      expect(command.cuts.map((cut) => cut.itemId).sort()).toEqual(['c1', 'c1a', 't1'])
    } finally {
      useEditorStore.setState({ linkedSelectionEnabled })
    }
  })

  it('cuts only the selected clip and its linked sound when one is under the playhead', async () => {
    const sent = installBridge(() => ({ revision: 2, items: [], affected: [] }))
    useSelectionStore.getState().selectItems(['c1'])
    await splitAllItemsAtFrame(45)
    const command = sent[0]
    if (command?.op !== 'splitItems') throw new Error('Expected splitItems')
    expect(command.cuts.map((cut) => cut.itemId).sort()).toEqual(['c1', 'c1a'])
  })

  it('dispatches splitItem, splitAllItemsAtFrame, and splitItemAtFrames as authoritative Rust splitItems commands with display seeds', async () => {
    type SplitCmd = Extract<EditorCommand, { op: 'splitItems' }>
    const sent = installBridge((command) => {
      const cuts = (command as SplitCmd).cuts
      const created = cuts.map((cut) => ({
        id: cut.newItemId!,
        type: cut.itemId === 'c1a' ? 'audio' : cut.itemId === 't1' ? 'text' : 'video',
        trackId: cut.itemId === 'c1a' ? 'a1' : cut.itemId === 't1' ? 'v2' : 'v1',
        from: cut.frame,
        durationInFrames: 30,
        ...(cut.itemId === 't1' ? { text: 't1' } : { mediaId: 'm1', sourceStart: cut.frame, sourceFps: 30, speed: 1 }),
      }))
      return {
        revision: 2,
        items: [
          { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 30, mediaId: 'm1', sourceStart: 0, sourceEnd: 30, sourceFps: 30, sourceDuration: 300, speed: 1, linkedGroupId: 'g1' },
          { id: 'c1a', type: 'audio', trackId: 'a1', from: 0, durationInFrames: 30, mediaId: 'm1', sourceStart: 0, sourceFps: 30, speed: 1, linkedGroupId: 'g1' },
          { id: 't1', type: 'text', trackId: 'v2', from: 0, durationInFrames: 30, text: 't1' },
          ...created,
        ],
        affected: cuts.flatMap((c) => [c.itemId, c.newItemId!]),
      }
    })

    const split = await splitItem('c1', 30)
    expect(split).not.toBeNull()
    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'splitItems',
      locked_track_ids: [],
    })
    const firstCuts = (sent[0] as SplitCmd).cuts
    expect(firstCuts.map((c) => [c.itemId, c.frame])).toEqual([
      ['c1', 30],
      ['c1a', 30],
    ])
    // Display metadata seeded from left half survives Rust projection onto the right half.
    expect(split?.rightItem.label).toBe('clip.mp4')

    // Reset items and verify splitAllItemsAtFrame dispatches one atomic splitItems batch.
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      { id: 't1', type: 'text', trackId: 'v2', from: 0, durationInFrames: 100, label: 'Lower third', text: 't1' } as TextItem,
    ])
    useSelectionStore.getState().clearSelection()
    const allCount = await splitAllItemsAtFrame(45)
    expect(allCount).toBe(2)
    expect(sent[1]?.op).toBe('splitItems')
    const allCuts = (sent[1] as SplitCmd).cuts
    expect(allCuts.map((c) => [c.itemId, c.frame])).toEqual([
      ['c1', 45],
      ['c1a', 45],
      ['t1', 45],
    ])

    // Reset items and verify multi-frame splitItemAtFrames dispatches all cuts in one atomic command.
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
      makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, mediaId: 'm1', sourceEnd: 90, sourceDuration: 300, linkedGroupId: 'g1' }),
    ])
    const multiCount = await splitItemAtFrames('c1', [20, 60])
    expect(multiCount).toBe(2)
    expect(sent[2]?.op).toBe('splitItems')
    const multiCuts = (sent[2] as SplitCmd).cuts
    expect(multiCuts.map((c) => [c.itemId, c.frame])).toEqual([
      ['c1', 60],
      ['c1a', 60],
      ['c1', 20],
      ['c1a', 20],
    ])
  })

  it('serializes rapid double splitItem clicks on the same clip, preserves concurrent user selection, and rolls back refused edgeTrim', async () => {
    type SplitCmd = Extract<EditorCommand, { op: 'splitItems' }>
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceEnd: 90, sourceDuration: 300 }),
      makeTimelineVideoItem({ id: 'other', trackId: 'v2', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceEnd: 90, sourceDuration: 300 }),
    ])
    useSelectionStore.getState().selectItems(['c1'])

    let liveItems: Array<Record<string, unknown>> = [
      { id: 'c1', type: 'video', trackId: 'v1', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1 },
      { id: 'other', type: 'video', trackId: 'v2', from: 0, durationInFrames: 90, mediaId: 'm1', sourceStart: 0, sourceEnd: 90, sourceFps: 30, sourceDuration: 300, speed: 1 },
    ]
    let releaseFirst!: () => void
    const firstGate = new Promise<void>((resolve) => {
      releaseFirst = resolve
    })
    const sent: SplitCmd[] = []
    let rev = 1

    const bridge = {
      applyCommand: async (command: EditorCommand) => {
        const splitCmd = command as SplitCmd
        sent.push(splitCmd)
        if (sent.length === 1) await firstGate
        const cut = splitCmd.cuts[0]!
        const next: Array<Record<string, unknown>> = []
        for (const item of liveItems) {
          if (item.id === cut.itemId) {
            const from = Number(item.from)
            const dur = Number(item.durationInFrames)
            const leftDur = cut.frame - from
            const rightDur = dur - leftDur
            next.push({ ...item, durationInFrames: leftDur, sourceEnd: Number(item.sourceStart) + leftDur })
            next.push({
              ...item,
              id: cut.newItemId!,
              from: cut.frame,
              durationInFrames: rightDur,
              sourceStart: Number(item.sourceStart) + leftDur,
            })
          } else {
            next.push(item)
          }
        }
        liveItems = next
        rev += 1
        return {
          revision: rev,
          command: 'splitItems',
          compositionId: null,
          changes: ['items'],
          affectedItemIds: [cut.itemId, cut.newItemId!],
          affectedFrameRanges: [],
        }
      },
      projectJson: async () =>
        JSON.stringify({
          schemaVersion: '2.1',
          metadata: { width: 256, height: 144, fps: 30 },
          timeline: { tracks: sessionTracks, items: liveItems, transitions: [], keyframes: [] },
        }),
      onDelta: () => () => {},
    } as unknown as SessionBridge
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    g.window ??= {}
    g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }

    // 1. User changes selection mid-IPC during a single split: split must not stomp user's selection.
    const firstPromise = splitItem('c1', 30)
    useSelectionStore.getState().selectItems(['other'])
    releaseFirst()
    const firstResult = await firstPromise
    expect(firstResult).not.toBeNull()
    expect(useSelectionStore.getState().selectedItemIds).toEqual(['other'])

    // 2. Rapid double split on the right half at frames 50 and 70 while first is queued.
    let releaseQueued!: () => void
    const queuedGate = new Promise<void>((resolve) => {
      releaseQueued = resolve
    })
    const origApply = bridge.applyCommand
    let holdNext = true
    bridge.applyCommand = async (cmd, base, media) => {
      if (holdNext) {
        holdNext = false
        await queuedGate
      }
      return origApply(cmd, base, media)
    }
    const rightId = firstResult!.rightItem.id
    const cutA = splitItem(rightId, 50)
    const cutB = splitItem(rightId, 70)
    releaseQueued()
    const [resA, resB] = await Promise.all([cutA, cutB])
    expect(resA).not.toBeNull()
    expect(resB).not.toBeNull()
    expect(sent).toHaveLength(3)
    expect(sent[1]!.cuts[0]!.itemId).toBe(rightId)
    expect(sent[2]!.cuts[0]!.itemId).toBe(resA!.rightItem.id)
    expect(toast.warning).not.toHaveBeenCalled()

    // 3. Refused trimItemStart warns user, drops undo step, and leaves items unchanged.
    const undoBeforeRefusal = useSessionStore.getState().undoEntries.length
    installBridge(() => {
      throw new Error('edgeTrim: delta -999 has no room')
    })
    await expect(trimItemStart('c1', -999)).resolves.toBeUndefined()
    expect(toast.warning).toHaveBeenCalled()
    expect(useSessionStore.getState().undoEntries.length).toBe(undoBeforeRefusal)
  })
})
