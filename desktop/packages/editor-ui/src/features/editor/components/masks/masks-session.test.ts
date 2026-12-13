import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { ShapeItem, TimelineItem, VideoItem } from '@/types/timeline'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  makeTimelineVideoItem,
} from '@/features/timeline/test-helpers'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { projectSessionJsonToStores } from '@/features/timeline/stores/session-projection'
import { commitMaskExpansion, setMaskMode, setShapesAsMasks } from './mask-edits'
import { setTrackMatteLayer, setTrackMatteMode, type TrackMatteLayer } from './track-matte'

type PatchOp = { op: string; in?: string; value?: Record<string, unknown> }

function shape(id: string, overrides: Partial<ShapeItem> = {}): ShapeItem {
  return {
    id,
    type: 'shape',
    trackId: 't1',
    from: 10,
    durationInFrames: 90,
    label: id,
    shapeType: 'rectangle',
    fillColor: '#ffffff',
    ...overrides,
  }
}

function video(id: string, overrides: Partial<VideoItem> = {}): VideoItem {
  return makeTimelineVideoItem({ id, trackId: 't1', label: id, ...overrides })
}

function expansionLane(itemId: string): ItemKeyframes {
  return {
    itemId,
    animationVersion: 2,
    properties: [
      { property: 'maskExpansion', keyframes: [{ id: 'k0', frame: 0, value: 4, easing: 'linear' }] },
    ],
  }
}

/** Seed the stores, open the in-memory session, and record every command it receives. */
async function openSession(items: TimelineItem[], keyframes: ItemKeyframes[] = []) {
  useItemsStore.getState().setItems(items)
  useKeyframesStore.getState().setKeyframes(keyframes)
  installTestSessionBridge()
  const bridge = window.editorHost!.session!
  const sent: EditorCommand[] = []
  const original = bridge.applyCommand.bind(bridge)
  vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, base, media) => {
    sent.push(typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command)
    return original(command, base, media)
  })
  await useSessionStore.getState().flush()
  return sent
}

/** The commands a step sent, after the session settles. */
async function commandsOf(sent: EditorCommand[], step: () => void): Promise<EditorCommand[]> {
  const before = sent.length
  step()
  await useSessionStore.getState().flush()
  return sent.slice(before)
}

function findUpserted(
  command: EditorCommand | undefined,
  id: string,
): Record<string, unknown> | undefined {
  if (!command) return undefined
  if (command.op === 'applyJsonPatch') {
    const ops = (JSON.parse(command.patch_json) as { ops: PatchOp[] }).ops
    return ops.find((o) => o.op === 'upsert' && o.in === 'items' && o.value?.id === id)?.value
  }
  if (command.op === 'upsertItems') {
    const items = JSON.parse(command.items_json) as Array<Record<string, unknown>>
    return items.find((item) => item.id === id)
  }
  if (command.op === 'patchItems') {
    const patches = JSON.parse(command.patches_json) as Array<Record<string, unknown>>
    return patches.find((patch) => patch.id === id)
  }
  if (command.op === 'batch') {
    for (let i = command.commands.length - 1; i >= 0; i -= 1) {
      const found = findUpserted(command.commands[i], id)
      if (found) return found
    }
  }
  return undefined
}

function upserted(command: EditorCommand | undefined, id: string): Record<string, unknown> {
  const found = findUpserted(command, id)
  if (!found) throw new Error(`no upsert of ${id} in ${command?.op}`)
  return found
}

const item = <T extends TimelineItem>(id: string) => useItemsStore.getState().itemById[id] as T
const lane = (id: string) =>
  useKeyframesStore
    .getState()
    .keyframesByItemId[id]?.properties.find((entry) => entry.property === 'maskExpansion')

describe('mask modes, mask expansion and track mattes through the session', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-masks',
      name: 'Masks',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30 },
    })
  })

  it('turns shapes into Add masks in one command, dropping their matte and the mattes that named them', async () => {
    const sent = await openSession([
      shape('s1', { trackMatte: { layerId: 'v1', mode: 'luma' } }),
      shape('s2'),
      video('v1', { trackMatte: { layerId: 's2', mode: 'alpha' } }),
      video('v2', { trackMatte: { layerId: 'v1', mode: 'alpha' } }),
    ])

    const commands = await commandsOf(sent, () => setShapesAsMasks([item<ShapeItem>('s1'), item<ShapeItem>('s2')], true))

    expect(commands).toHaveLength(1)
    for (const id of ['s1', 's2']) {
      expect(upserted(commands[0], id)).toMatchObject({ isMask: true, maskMode: 'add', maskExpansion: 0 })
    }
    expect(upserted(commands[0], 's1').trackMatte ?? null).toBeNull()
    expect(upserted(commands[0], 'v1').trackMatte ?? null).toBeNull()
    expect(item<VideoItem>('v2').trackMatte).toEqual({ layerId: 'v1', mode: 'alpha' })
  })

  it('turning a mask back into a shape clears its mode, expansion and expansion keys', async () => {
    const sent = await openSession(
      [shape('m1', { isMask: true, maskMode: 'subtract', maskExpansion: 12 })],
      [expansionLane('m1')],
    )

    const commands = await commandsOf(sent, () => setShapesAsMasks([item<ShapeItem>('m1')], false))

    expect(commands).toHaveLength(1)
    expect(upserted(commands[0], 'm1').fillColor).toBeTruthy()
    const stored = item<ShapeItem>('m1')
    expect(stored.isMask).toBe(false)
    expect(stored.maskMode).toBeUndefined()
    expect(stored.maskExpansion).toBeUndefined()
    expect(lane('m1')).toBeUndefined()
  })

  it('writes the chosen mode to every selected mask in one command', async () => {
    const sent = await openSession([
      shape('m1', { isMask: true }),
      shape('m2', { isMask: true, maskMode: 'intersect' }),
    ])

    const commands = await commandsOf(sent, () =>
      setMaskMode([item<ShapeItem>('m1'), item<ShapeItem>('m2')], 'difference'),
    )

    expect(commands).toHaveLength(1)
    expect(upserted(commands[0], 'm1')).toMatchObject({ maskMode: 'difference' })
    expect(upserted(commands[0], 'm2')).toMatchObject({ maskMode: 'difference' })
  })

  it('keys an expansion on a mask whose lane has keys and stores it on one without, in one command', async () => {
    const sent = await openSession(
      [shape('keyed', { isMask: true, maskExpansion: 2 }), shape('plain', { isMask: true })],
      [expansionLane('keyed')],
    )
    const keyframes = new Map(
      ['keyed', 'plain'].map((id) => [id, useKeyframesStore.getState().keyframesByItemId[id] ?? null]),
    )

    const commands = await commandsOf(sent, () =>
      commitMaskExpansion([item<ShapeItem>('keyed'), item<ShapeItem>('plain')], -25, keyframes, 40),
    )

    expect(commands).toHaveLength(1)
    expect(lane('keyed')?.keyframes.map((k) => [k.frame, k.value])).toEqual([
      [0, 4],
      [30, -25],
    ])
    expect(item<ShapeItem>('keyed').maskExpansion).toBe(2)
    expect(item<ShapeItem>('plain').maskExpansion).toBe(-25)
    expect(upserted(commands[0], 'plain')).toMatchObject({ maskExpansion: -25 })
    expect(lane('plain')).toBeUndefined()
  })

  it('sets a matte layer (keeping a mode or starting at alpha), changes the mode, and None removes it', async () => {
    const sent = await openSession([
      video('v1'),
      video('v2', { trackMatte: { layerId: 'old', mode: 'luma' } }),
      video('matte'),
    ])
    const targets = () => [item<TrackMatteLayer>('v1'), item<TrackMatteLayer>('v2')]

    let commands = await commandsOf(sent, () => setTrackMatteLayer(targets(), 'matte'))
    expect(commands).toHaveLength(1)
    expect(upserted(commands[0], 'v1').trackMatte).toEqual({ layerId: 'matte', mode: 'alpha' })
    expect(upserted(commands[0], 'v2').trackMatte).toEqual({ layerId: 'matte', mode: 'luma' })

    commands = await commandsOf(sent, () => setTrackMatteMode(targets(), 'lumaInverted'))
    expect(commands).toHaveLength(1)
    expect(upserted(commands[0], 'v1').trackMatte).toEqual({ layerId: 'matte', mode: 'lumaInverted' })
    expect(upserted(commands[0], 'v2').trackMatte).toEqual({ layerId: 'matte', mode: 'lumaInverted' })

    commands = await commandsOf(sent, () => setTrackMatteLayer(targets(), null))
    expect(commands).toHaveLength(1)
    expect(upserted(commands[0], 'v1').trackMatte ?? null).toBeNull()
    expect(upserted(commands[0], 'v2').trackMatte ?? null).toBeNull()
    expect(item<VideoItem>('v1').trackMatte).toBeUndefined()
  })

  it('reads the three fields back through undo, redo and a projected session document', async () => {
    await openSession([shape('m1', { isMask: true }), video('v1'), video('matte')])
    const flush = () => useSessionStore.getState().flush()

    setMaskMode([item<ShapeItem>('m1')], 'subtract')
    await flush()
    commitMaskExpansion([item<ShapeItem>('m1')], 15, new Map(), 0)
    await flush()
    setTrackMatteLayer([item<TrackMatteLayer>('v1')], 'matte')
    await flush()

    await useSessionStore.getState().undo()
    expect(item<VideoItem>('v1').trackMatte).toBeUndefined()
    expect(item<ShapeItem>('m1')).toMatchObject({ maskMode: 'subtract', maskExpansion: 15 })
    await useSessionStore.getState().undo()
    expect(item<ShapeItem>('m1').maskExpansion).toBeUndefined()
    await useSessionStore.getState().redo()
    await useSessionStore.getState().redo()
    expect(item<VideoItem>('v1').trackMatte).toEqual({ layerId: 'matte', mode: 'alpha' })
    expect(item<ShapeItem>('m1')).toMatchObject({ maskMode: 'subtract', maskExpansion: 15 })

    projectSessionJsonToStores(
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1', order: 0 }],
          items: [
            shape('m1', { isMask: true, maskMode: 'difference', maskExpansion: -3.5 }),
            video('v1', { trackMatte: { layerId: 'matte', mode: 'lumaInverted' } }),
            video('matte'),
          ],
        },
      }),
      useSessionStore.getState().displayMeta,
    )
    expect(item<ShapeItem>('m1')).toMatchObject({ maskMode: 'difference', maskExpansion: -3.5 })
    expect(item<VideoItem>('v1').trackMatte).toEqual({ layerId: 'matte', mode: 'lumaInverted' })
  })
})
