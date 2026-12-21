import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { EditorCommand, HostBridge, SessionBridge } from '@editor/host-bridge'
import type { AudioItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '../../items-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useSessionStore } from '../../session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { splitAllItemsAtFrame, splitItem } from './split-actions'
import { rippleTrimItem, trimItemStart } from './trim-actions'
import { joinItems } from './join-actions'
import { rateStretchItem, rateStretchItems, resetSpeedWithRipple } from './rate-stretch-actions'
import { closeGapAtPosition, rippleDeleteItems } from '../item-actions'
import { useEditorStore } from '@/shared/state/editor'
import { getSynchronizedLinkedItems } from '../../../utils/linked-items'
import { canJoinMultipleItems } from '../../../utils/clip-utils'
import { smoothEditClip } from '@/studio/smooth-edit/action'
import { applySmoothPlan } from '@/studio/smooth-edit/timeline'
import { useMarkersStore } from '../../markers-store'
import { projectSessionJsonToStores } from '../../session-projection'

function makeTrack(id = 'track-v1', kind: 'video' | 'audio' = 'video', order = 0): TimelineTrack {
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
    sourceStart: 30,
    sourceEnd: 90,
    sourceDuration: 300,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

function installDispatchSpy(
  response: (cmd: EditorCommand) => { items: unknown[]; keyframes?: unknown[] },
): EditorCommand[] {
  const sent: EditorCommand[] = []
  let latest = { items: [] as unknown[], keyframes: [] as unknown[], markers: [] as unknown[] }
  let prevMarkers: unknown[] = []
  let rev = 1
  const extractMarkers = (cmd: EditorCommand): unknown[] | undefined => {
    if (cmd.op === 'setMarkers') return [...cmd.markers]
    if (cmd.op === 'batch') {
      let found: unknown[] | undefined
      for (const sub of cmd.commands) {
        const m = extractMarkers(sub)
        if (m !== undefined) found = m
      }
      return found
    }
    return undefined
  }
  const bridge = {
    applyCommand: async (command: EditorCommand) => {
      sent.push(command)
      const nextMarkers = extractMarkers(command)
      prevMarkers = latest.markers
      latest = {
        keyframes: [],
        ...response(command),
        markers: nextMarkers ?? latest.markers,
      }
      rev += 1
      return {
        revision: rev,
        command: command.op,
        compositionId: null,
        changes: ['items', 'keyframes'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    },
    undo: async () => {
      latest = { ...latest, markers: prevMarkers }
      rev += 1
      return {
        revision: rev,
        command: 'undo',
        compositionId: null,
        changes: ['items'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    },
    projectJson: async () =>
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 1280, height: 720, fps: 30 },
        timeline: {
          tracks: useItemsStore.getState().tracks.map((t) => ({
            id: t.id,
            order: t.order,
            visible: t.visible,
            muted: t.muted,
            solo: t.solo,
            volume: t.volume ?? 0,
            locked: t.locked,
            syncLock: t.syncLock ?? true,
          })),
          items: latest.items,
          transitions: [],
          keyframes: latest.keyframes,
          markers: latest.markers,
        },
      }),
    onDelta: () => () => {},
  } as unknown as SessionBridge
  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }
  return sent
}

describe('authoritative Rust editorial action dispatch & projection', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useProjectStore.getState().setCurrentProject({
      id: 'proj-ed',
      name: 'Editorial',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1280, height: 720, fps: 30 },
    })
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([])
    useKeyframesStore.getState().setKeyframes([])
    useTransitionsStore.getState().setTransitions([])
    useSessionStore.setState({ sessionOpen: true })
  })

  afterEach(() => {
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    if (g.window?.editorHost) delete (g.window.editorHost as Record<string, unknown>).session
  })

  it('dispatches splitItems and projects Rust-computed halves and keyframes', async () => {
    const clip = makeVideo({ id: 'vid-1', from: 0, durationInFrames: 60 })
    useItemsStore.getState().setItems([clip])
    const sent = installDispatchSpy((cmd) => {
      if (cmd.op !== 'splitItems') return { items: [clip] }
      const cut = cmd.cuts[0]!
      return {
        items: [
          { ...clip, durationInFrames: 30, sourceEnd: 60 },
          { ...clip, id: cut.newItemId, from: 30, durationInFrames: 30, sourceStart: 60, sourceEnd: 90 },
        ],
        keyframes: [
          {
            itemId: 'vid-1',
            lanes: [{ property: 'x', keyframes: [{ id: 'k1', frame: 0, value: 0, easing: 'linear' }, { id: 'k2', frame: 60, value: 100, easing: 'linear' }] }],
          },
          {
            itemId: cut.newItemId,
            lanes: [{ property: 'x', keyframes: [{ id: 'k1', frame: -30, value: 0, easing: 'linear' }, { id: 'k2', frame: 30, value: 100, easing: 'linear' }] }],
          },
        ],
      }
    })

    const split = await splitItem('vid-1', 30)
    expect(split).not.toBeNull()
    expect(sent).toHaveLength(1)
    expect(sent[0]?.op).toBe('splitItems')
    const rightKfs = useKeyframesStore.getState().getAllKeyframesForProperty(split!.rightItem.id, 'x')
    expect(rightKfs.map((k) => k.frame)).toEqual([-30, 30])
  })

  it('dispatches edgeTrim on trimItemStart and projects shifted keyframes', async () => {
    const clip = makeVideo({ id: 'vid-1', from: 0, durationInFrames: 60 })
    useItemsStore.getState().setItems([clip])
    const sent = installDispatchSpy(() => ({
      items: [{ ...clip, from: 15, durationInFrames: 45, sourceStart: 45, sourceEnd: 90 }],
      keyframes: [
        {
          itemId: 'vid-1',
          lanes: [{ property: 'x', keyframes: [{ id: 'k1', frame: -15, value: 0, easing: 'linear' }, { id: 'k2', frame: 45, value: 100, easing: 'linear' }] }],
        },
      ],
    }))

    await trimItemStart('vid-1', 15)
    expect(sent).toEqual([
      expect.objectContaining({ op: 'edgeTrim', item_id: 'vid-1', edge: 'start', delta: 15 }),
    ])
    expect(useItemsStore.getState().itemById['vid-1']?.from).toBe(15)
    expect(
      useKeyframesStore.getState().getAllKeyframesForProperty('vid-1', 'x').map((k) => k.frame),
    ).toEqual([-15, 45])
  })

  it('dispatches joinItems with linked counterpart pairs and projects merged item', async () => {
    useItemsStore.getState().setTracks([makeTrack('track-v1', 'video', 0), makeTrack('track-a1', 'audio', 1)])
    const p1 = makeVideo({ id: 'p1', from: 0, durationInFrames: 30, sourceStart: 0, sourceEnd: 30, linkedGroupId: 'g1' })
    const p2 = makeVideo({ id: 'p2', from: 30, durationInFrames: 30, sourceStart: 30, sourceEnd: 60, linkedGroupId: 'g2' })
    const a1: AudioItem = {
      id: 'a1',
      type: 'audio',
      trackId: 'track-a1',
      from: 0,
      durationInFrames: 30,
      label: 'A1',
      mediaId: 'm1',
      src: 'blob:a',
      sourceStart: 0,
      sourceEnd: 30,
      sourceDuration: 120,
      sourceFps: 30,
      speed: 1,
      linkedGroupId: 'g1',
    }
    const a2: AudioItem = { ...a1, id: 'a2', from: 30, sourceStart: 30, sourceEnd: 60, linkedGroupId: 'g2' }
    useItemsStore.getState().setItems([p1, p2, a1, a2])

    const sent = installDispatchSpy(() => ({
      items: [
        { ...p1, durationInFrames: 60, sourceEnd: 90 },
        { ...a1, durationInFrames: 60, sourceEnd: 60 },
      ],
    }))

    await joinItems(['p1', 'p2'])
    expect(sent).toEqual([
      {
        op: 'joinItems',
        composition_id: undefined,
        groups: [
          ['p1', 'p2'],
          ['a1', 'a2'],
        ],
        locked_track_ids: [],
      },
    ])
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['p1', 'a1'])
  })

  it.each(['video', 'audio', 'both'])('joins three linked sections in one undo step from %s selection', async (selection) => {
    useItemsStore.getState().setTracks([makeTrack(), makeTrack('a1', 'audio', 1)])
    const video = [0, 30, 60].map((from, index) => makeVideo({
      id: `v${index}`, from, durationInFrames: 30, sourceStart: from, sourceEnd: from + 30,
      linkedGroupId: `g${index}`, originId: 'v0',
    }))
    const audio: AudioItem[] = video.map((clip, index) => ({
      ...clip, type: 'audio', trackId: 'a1', id: `a${index}`, originId: 'a0',
    }))
    const all = [...video, ...audio]
    useItemsStore.getState().setItems(all)
    const selected = selection === 'video' ? video : selection === 'audio' ? audio : all
    const sent = installDispatchSpy(() => ({ items: [] }))
    expect(canJoinMultipleItems(selected)).toBe(true)
    expect(canJoinMultipleItems([...video, ...audio.slice(1)])).toBe(false)
    expect(canJoinMultipleItems([...video, ...audio.map((clip) => ({ ...clip, linkedGroupId: undefined }))])).toBe(false)
    await joinItems(selected.map((clip) => clip.id).reverse())
    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'joinItems',
      groups: expect.arrayContaining([['v0', 'v1', 'v2'], ['a0', 'a1', 'a2']]),
    })
  })

  it.each(['locked', 'locked group', 'different takes'])('joins the video alone when linked audio is ineligible (%s)', async (reason) => {
    const tracks = [
      makeTrack(),
      { ...makeTrack('a1', 'audio', 1), parentTrackId: 'group', locked: reason === 'locked' },
      { ...makeTrack('group', 'audio', 2), isGroup: true, locked: reason === 'locked group' },
    ]
    useItemsStore.getState().setTracks(tracks)
    const video = [0, 30].map((from, index) => makeVideo({
      id: `v${index}`, from, durationInFrames: 30, sourceStart: from, sourceEnd: from + 30,
      linkedGroupId: `g${index}`, originId: 'v0',
    }))
    const audio: AudioItem[] = video.map((clip, index) => ({
      ...clip, type: 'audio', trackId: 'a1', id: `a${index}`,
      originId: reason === 'different takes' ? `a${index}` : 'a0',
    }))
    const all = [...video, ...audio]
    useItemsStore.getState().setItems(all)
    const sent = installDispatchSpy(() => ({ items: all }))
    for (const selection of [video, all]) {
      useItemsStore.getState().setTracks(tracks)
      useItemsStore.getState().setItems(all)
      await joinItems(selection.map((clip) => clip.id))
      expect(sent.at(-1)).toMatchObject({
        op: 'joinItems', groups: [['v0', 'v1']],
        locked_track_ids: reason === 'different takes' ? [] : ['a1'],
      })
    }
    expect(sent).toHaveLength(2)
    expect(canJoinMultipleItems(all)).toBe(true)
    expect(canJoinMultipleItems(audio, ['a1'])).toBe(false)
    expect(canJoinMultipleItems(all, ['a1'])).toBe(true)
    useItemsStore.getState().setTracks(tracks)
    useItemsStore.getState().setItems(all)
    await joinItems(['a0', 'a1'])
    expect(sent).toHaveLength(2)
  })

  it('dispatches rateStretch for both rateStretchItem and resetSpeedWithRipple', async () => {
    const clip = makeVideo({ id: 'v1', from: 10, durationInFrames: 30, sourceStart: 0, sourceEnd: 60, speed: 2 })
    useItemsStore.getState().setItems([clip])
    const sent = installDispatchSpy(() => ({
      items: [{ ...clip, durationInFrames: 60, speed: 1 }],
    }))

    await rateStretchItem('v1', 10, 60, 0.5, { keepSpeedCurve: true, rippleOverlapOnly: true })
    expect(sent[0]).toEqual({
      op: 'rateStretch',
      composition_id: undefined,
      targets: [
        {
          item_id: 'v1',
          new_from: 10,
          new_duration: 60,
          new_speed: 0.5,
          linked_item_ids: [],
          keep_speed_curve: true,
        },
      ],
      ripple_mode: 'overlapOnly',
      locked_track_ids: [],
    })

    useItemsStore.getState().setItems([clip])
    await resetSpeedWithRipple(['v1'])
    expect(sent[1]).toEqual({
      op: 'rateStretch',
      composition_id: undefined,
      targets: [
        {
          item_id: 'v1',
          new_from: 10,
          new_duration: 60,
          new_speed: 1,
          linked_item_ids: [],
          keep_speed_curve: false,
        },
      ],
      ripple_mode: 'growthOnly',
      locked_track_ids: [],
    })
  })

  it('dispatches rippleDeleteItems and closeGap with sync-locked tracks', async () => {
    useItemsStore.getState().setTracks([
      makeTrack('track-v1', 'video', 0),
      { ...makeTrack('track-v2', 'video', 1), syncLock: true },
    ])
    const c1 = makeVideo({ id: 'c1', from: 0, durationInFrames: 30 })
    const c2 = makeVideo({ id: 'c2', from: 60, durationInFrames: 30 })
    useItemsStore.getState().setItems([c1, c2])
    const sent = installDispatchSpy(() => ({ items: [{ ...c1 }, { ...c2, from: 30 }] }))

    await closeGapAtPosition('track-v1', 45)
    expect(sent[0]).toEqual({
      op: 'closeGap',
      composition_id: undefined,
      track_id: 'track-v1',
      frame: 45,
      sync_locked_track_ids: ['track-v1', 'track-v2'],
      locked_track_ids: [],
    })

    await rippleDeleteItems(['c1'])
    expect(sent[1]).toEqual({
      op: 'rippleDeleteItems',
      composition_id: undefined,
      item_ids: ['c1'],
      sync_locked_track_ids: ['track-v1', 'track-v2'],
      locked_track_ids: [],
      linked_selection: true,
    })
  })

  it.each([
    ['composition', 24, 30],
    ['composition', 24000 / 1001, 30000 / 1001],
    ['reverse', 24, 30],
  ] as const)(
    'keeps %s audio linked on the next ripple after a fractional %f-in-%f trim',
    async (kind, sourceFps, fps) => {
      const reversed = kind === 'reverse'
      const timing = {
        from: 0, durationInFrames: 29, linkedGroupId: 'av', sourceFps, speed: 1,
        ...(reversed ? { isReversed: true, mediaId: 'm1' } : { compositionId: 'inner' }),
      }
      const picture = {
        ...timing, id: 'picture', trackId: 'v1',
        ...(reversed
          ? { type: 'video', sourceStart: 0.8, sourceEnd: 24, sourceDuration: 24 }
          : {
              type: 'composition', compositionWidth: 640, compositionHeight: 360,
              sourceFps: undefined, sourceStart: 0, sourceFrameOffset: { num: 4, den: 5 },
            }),
      }
      const audio = { ...timing, id: 'sound', type: 'audio', trackId: 'a1', mediaId: reversed ? 'm1' : '', sourceStart: 0.8 }
      const items = [picture, audio]
      const previous = useEditorStore.getState().linkedSelectionEnabled
      useEditorStore.setState({ linkedSelectionEnabled: true })
      try {
        projectSessionJsonToStores(JSON.stringify({
          schemaVersion: '2.1',
          metadata: { width: 1280, height: 720, fps },
          timeline: {
            tracks: [makeTrack('v1'), makeTrack('a1', 'audio', 1)], items,
            compositions: reversed ? [] : [{
              id: 'inner', width: 640, height: 360, fps: sourceFps, durationInFrames: 24,
              tracks: [], items: [], transitions: [], keyframes: [],
            }],
          },
        }))
        const projected = useItemsStore.getState().items
        expect(getSynchronizedLinkedItems(projected, 'sound').map((i) => i.id).sort())
          .toEqual(['picture', 'sound'])
        const visual = projected.find((i) => i.id === 'picture')
        expect(visual?.sourceStart).toBe(reversed ? 0.8 : 0)
        if (!reversed) {
          expect(visual?.sourceFrameOffset).toEqual({ num: 4, den: 5 })
          for (const patch of [{ compositionId: 'other' }, { sourceFps: 30 }]) {
            const mismatched = projected.map((i) => (i.type === 'audio' ? { ...i, ...patch } : i))
            expect(getSynchronizedLinkedItems(mismatched, 'picture').map((i) => i.id)).toEqual(['picture'])
          }
        }
        const slipped = projected.map((i) => (i.id === 'sound' ? { ...i, sourceStart: 1 } : i))
        expect(getSynchronizedLinkedItems(slipped, 'picture').map((i) => i.id)).toEqual(['picture'])
        const sent = installDispatchSpy(() => ({ items }))
        await rippleTrimItem('picture', 'end', -1)
        expect(sent[0]).toMatchObject({ op: 'rippleTrim', linked_item_ids: ['sound'] })
        expect(sent[0]).not.toHaveProperty('linked_selection', false)
      } finally {
        useEditorStore.setState({ linkedSelectionEnabled: previous })
      }
    },
  )

  it('keeps consecutive 24-in-30 A/V trims synchronized via rational sourceEnd', () => {
    const vid = makeVideo({
      id: 'v24',
      trackId: 'track-v1',
      from: 11,
      durationInFrames: 18,
      sourceFps: 24,
      sourceStart: 8,
      sourceFrameOffset: { num: 4, den: 5 },
      sourceEnd: 23,
      linkedGroupId: 'lg-24',
    })
    const aud: AudioItem = {
      id: 'a24',
      type: 'audio',
      trackId: 'track-a1',
      from: 11,
      durationInFrames: 18,
      label: 'A24',
      mediaId: 'm1',
      src: 'blob:a24',
      sourceFps: 24,
      sourceStart: 8,
      sourceFrameOffset: { num: 4, den: 5 },
      sourceEnd: 23.2,
      sourceDuration: 120,
      speed: 1,
      linkedGroupId: 'lg-24',
    }
    const synced = getSynchronizedLinkedItems([vid, aud], 'v24')
    expect(synced.map((i) => i.id).sort()).toEqual(['a24', 'v24'])
  })

  it('respects linkedSelectionEnabled when rateStretchItems resolves omitted linked_item_ids', async () => {
    useItemsStore.getState().setTracks([makeTrack('track-v1', 'video', 0), makeTrack('track-a1', 'audio', 1)])
    const vid = makeVideo({ id: 'v1', from: 0, durationInFrames: 60, sourceStart: 0, sourceEnd: 60, linkedGroupId: 'g1' })
    const aud: AudioItem = {
      id: 'a1',
      type: 'audio',
      trackId: 'track-a1',
      from: 0,
      durationInFrames: 60,
      label: 'A1',
      mediaId: 'm1',
      src: 'blob:a1',
      sourceStart: 0,
      sourceEnd: 60,
      sourceDuration: 120,
      sourceFps: 30,
      speed: 1,
      linkedGroupId: 'g1',
    }
    useItemsStore.getState().setItems([vid, aud])
    const sent = installDispatchSpy(() => ({ items: [{ ...vid, durationInFrames: 30, speed: 2 }, aud] }))

    useEditorStore.setState({ linkedSelectionEnabled: false })
    try {
      await rateStretchItems([
        { item_id: 'v1', new_from: 0, new_duration: 30, new_speed: 2, keep_speed_curve: false },
      ])
      expect(sent[0]).toEqual(
        expect.objectContaining({
          op: 'rateStretch',
          targets: [expect.objectContaining({ item_id: 'v1', linked_item_ids: [] })],
        }),
      )

      useItemsStore.getState().setItems([vid, aud])
      useEditorStore.setState({ linkedSelectionEnabled: true })
      await rateStretchItems([
        { item_id: 'v1', new_from: 0, new_duration: 30, new_speed: 2, keep_speed_curve: false },
      ])
      expect(sent[1]).toEqual(
        expect.objectContaining({
          op: 'rateStretch',
          targets: [expect.objectContaining({ item_id: 'v1', linked_item_ids: ['a1'] })],
        }),
      )
    } finally {
      useEditorStore.setState({ linkedSelectionEnabled: true })
    }
  })

  it('splits unlocked anchor while skipping locked linked partner and serializes splitAllItemsAtFrame (M2, M3)', async () => {
    useItemsStore.getState().setTracks([
      makeTrack('track-v1', 'video', 0),
      { ...makeTrack('track-a1', 'audio', 1), locked: true },
    ])
    const vid = makeVideo({ id: 'v1', from: 0, durationInFrames: 90, linkedGroupId: 'g-lock' })
    const aud: AudioItem = {
      id: 'a1',
      type: 'audio',
      trackId: 'track-a1',
      from: 0,
      durationInFrames: 90,
      label: 'A1',
      mediaId: 'm1',
      src: 'blob:a1',
      sourceStart: 0,
      sourceEnd: 90,
      sourceDuration: 120,
      sourceFps: 30,
      speed: 1,
      linkedGroupId: 'g-lock',
    }
    useItemsStore.getState().setItems([vid, aud])
    const sent = installDispatchSpy((cmd) => {
      if (cmd.op !== 'splitItems') return { items: useItemsStore.getState().items }
      const cut = cmd.cuts[0]!
      const cur = useItemsStore.getState().items
      const target = cur.find((i) => i.id === cut.itemId)!
      return {
        items: [
          ...cur.filter((i) => i.id !== target.id),
          { ...target, durationInFrames: cut.frame - target.from, linkedGroupId: undefined },
          {
            ...target,
            id: cut.newItemId,
            from: cut.frame,
            durationInFrames: target.from + target.durationInFrames - cut.frame,
            linkedGroupId: undefined,
          },
        ],
      }
    })

    const res = await splitItem('v1', 30)
    expect(res).not.toBeNull()
    expect(sent[0]).toEqual(
      expect.objectContaining({
        op: 'splitItems',
        cuts: [expect.objectContaining({ itemId: 'v1', frame: 30 })],
      }),
    )

    // Back-to-back splitAllItemsAtFrame calls serialize so the second sees the right half from the first.
    const [g1, g2] = await Promise.all([splitAllItemsAtFrame(50), splitAllItemsAtFrame(70)])
    expect(g1).toBe(1)
    expect(g2).toBe(1)
    expect(sent).toHaveLength(3)
    expect(sent[2]?.op).toBe('splitItems')
  })

  it('commits smoothEditClip and applySmoothPlan as ONE atomic batch and ONE undo step (incl. beat markers) and blocks strictZoom on growing clips', async () => {
    useItemsStore.getState().setTracks([
      makeTrack('track-v1', 'video', 0),
      makeTrack('track-a1', 'audio', 1),
    ])
    useMarkersStore.getState().setMarkers([])

    // 1. Growing clip with outgoing transition: strictZoom must block before dispatching anything.
    const growing = makeVideo({ id: 'v-grow', from: 0, durationInFrames: 20, sourceStart: 0, sourceEnd: 40 })
    const right = makeVideo({ id: 'v-right', from: 20, durationInFrames: 40, sourceStart: 40, sourceEnd: 80 })
    useItemsStore.getState().setItems([growing, right])
    useTransitionsStore.getState().setTransitions([
      {
        id: 'tr-grow',
        type: 'crossfade',
        presentation: 'fade',
        timing: 'linear',
        leftClipId: 'v-grow',
        rightClipId: 'v-right',
        trackId: 'track-v1',
        durationInFrames: 10,
        alignment: 0.5,
      },
    ])
    const blockedSent = installDispatchSpy(() => ({ items: [growing, right] }))
    const blocked = await smoothEditClip('v-grow', {
      peak: 1,
      slow: 0.5,
      zoom: 0.08,
      strictZoom: true,
    })
    expect(blocked?.zoomBlocked).toBe(true)
    expect(blockedSent).toHaveLength(0)

    // 2. Clean clip: smoothEditClip dispatches ONE batch command (1 undo step).
    useTransitionsStore.getState().setTransitions([])
    const cleanClip = makeVideo({ id: 'v-clean', from: 0, durationInFrames: 60, sourceStart: 0, sourceEnd: 60, sourceDuration: 200 })
    useItemsStore.getState().setItems([cleanClip])
    const clipSent = installDispatchSpy(() => ({
      items: [
        {
          ...cleanClip,
          durationInFrames: 54,
          speedCurve: { keys: [{ frame: 0, speed: 2 }, { frame: 27, speed: 0.5 }, { frame: 54, speed: 2 }] },
          motionBlur: { shutterDegrees: 180, smoothSlowMotion: 'optical-flow' },
        },
      ],
    }))
    const undoBeforeClip = useSessionStore.getState().undoDepth
    const outcome = await smoothEditClip('v-clean', { zoom: 0.08 })
    expect(outcome).toBeDefined()
    expect(clipSent).toHaveLength(1)
    expect(clipSent[0]?.op).toBe('batch')
    expect(useSessionStore.getState().undoDepth).toBe(undoBeforeClip + 1)

    // 3. Whole timeline applySmoothPlan: ONE atomic batch, ONE undo step, ONE undo reverts beat markers too.
    const song: AudioItem = {
      id: 'song-1',
      type: 'audio',
      trackId: 'track-a1',
      from: 0,
      durationInFrames: 240,
      label: 'Song',
      mediaId: 'm-song',
      src: 'blob:song',
      sourceStart: 0,
      sourceEnd: 240,
      sourceDuration: 240,
      sourceFps: 30,
      speed: 1,
    }
    const v1 = makeVideo({ id: 'v1', from: 0, durationInFrames: 60, sourceStart: 0, sourceEnd: 60, sourceDuration: 300 })
    const v2 = makeVideo({ id: 'v2', from: 60, durationInFrames: 60, sourceStart: 0, sourceEnd: 60, sourceDuration: 300 })
    useItemsStore.getState().setItems([v1, v2, song])
    const planSent = installDispatchSpy(() => ({ items: [v1, v2, song] }))
    const bridge = window.editorHost!.session!

    const undoBeforePlan = useSessionStore.getState().undoDepth
    const beats = [0, 15, 30, 45, 60, 75, 90, 105, 120]
    await applySmoothPlan('song-1', { beats, bars: [0, 60, 120] }, 1, { crossfade: false })
    expect(planSent).toHaveLength(1)
    expect(planSent[0]?.op).toBe('batch')
    if (planSent[0]?.op === 'batch') {
      expect(planSent[0].commands.some((cmd) => cmd.op === 'setMarkers')).toBe(true)
    }
    expect(useSessionStore.getState().undoDepth).toBe(undoBeforePlan + 1)
    expect(useMarkersStore.getState().markers).toHaveLength(beats.length)

    projectSessionJsonToStores(await bridge.projectJson(), null)
    expect(useMarkersStore.getState().markers).toHaveLength(beats.length)

    await useSessionStore.getState().undo()
    expect(useSessionStore.getState().undoDepth).toBe(undoBeforePlan)
    expect(useMarkersStore.getState().markers).toHaveLength(0)
  })
})
