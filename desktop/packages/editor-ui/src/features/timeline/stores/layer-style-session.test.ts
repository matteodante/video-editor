import { usePlaybackStore } from '@/shared/state/playback'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { CompositionItem, TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { createLayerStyle } from '@/types/layer-style'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import { useItemsStore } from './items-store'
import { useKeyframesStore } from './keyframes-store'
import { useSessionStore } from './session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { projectSessionJsonToStores } from './session-projection'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore } from './compositions-store'
import { updateItem } from './actions/item-actions'
import { addEffect, updateEffect } from './actions/effect-actions'
import {
  addLayerStyle,
  removeLayerStyle,
  setTimeRemap,
  updateLayerStyle,
} from './actions/layer-style-actions'
import { addKeyframes } from './actions/keyframe-actions'
import { commitLayerStyleNumber } from '@/features/effects/utils/layer-style-edits'
import { commitTimeRemapSeconds } from '@/features/editor/components/properties-sidebar/clip-panel/time-remap-utils'

function compositionItem(overrides: Partial<CompositionItem> = {}): CompositionItem {
  return {
    id: 'comp-item',
    type: 'composition',
    trackId: 't1',
    from: 0,
    durationInFrames: 90,
    label: 'Title',
    compositionId: 'comp-1',
    compositionWidth: 1920,
    compositionHeight: 1080,
    ...overrides,
  }
}

function lane(itemId: string, property: string): ItemKeyframes {
  return {
    itemId,
    animationVersion: 2,
    properties: [
      {
        property: property as ItemKeyframes['properties'][number]['property'],
        keyframes: [{ id: `${property}-k0`, frame: 0, value: 3, easing: 'linear' }],
      },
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
  return { sent, bridge }
}

function flattenCommands(command: EditorCommand | undefined): EditorCommand[] {
  if (!command) return []
  return command.op === 'batch' ? command.commands.flatMap((c) => flattenCommands(c)) : [command]
}

function findItemMutationInCommand(
  command: EditorCommand | undefined,
  id: string,
): Record<string, unknown> | undefined {
  if (!command) return undefined
  if (command.op === 'insertItems') {
    const items = JSON.parse(command.items_json) as Array<Record<string, unknown>>
    return items.find((item) => item.id === id)
  }
  if (command.op === 'patchItems') {
    const patches = JSON.parse(command.patches_json) as Array<Record<string, unknown>>
    return patches.find((patch) => patch.id === id)
  }
  if (command.op === 'batch') {
    for (let i = command.commands.length - 1; i >= 0; i -= 1) {
      const found = findItemMutationInCommand(command.commands[i], id)
      if (found) return found
    }
  }
  return undefined
}

function upsertedItem(command: EditorCommand | undefined, id: string): Record<string, unknown> {
  const found = findItemMutationInCommand(command, id)
  if (!found) throw new Error(`no item edit of ${id} in ${command?.op}`)
  return found
}

describe('layer styles and time remap through the session', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-styles',
      name: 'Styles',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30 },
    })
  })

  it('creates each kind at the values Rust LayerStyle::with_defaults serializes', () => {
    const shared = {
      enabled: true,
      secondaryColor: '#000000',
      opacity: 0.75,
      angle: 120,
      distance: 5,
      size: 5,
      soften: 0,
      depth: 100,
      altitude: 30,
      position: 'outside',
    }
    expect(createLayerStyle('a', 'dropShadow')).toEqual({ id: 'a', kind: 'dropShadow', color: '#000000', spread: 0, ...shared })
    expect(createLayerStyle('a', 'innerShadow')).toEqual({ id: 'a', kind: 'innerShadow', color: '#000000', choke: 0, ...shared })
    expect(createLayerStyle('a', 'outerGlow')).toEqual({ id: 'a', kind: 'outerGlow', color: '#ffffbe', spread: 0, ...shared })
    expect(createLayerStyle('a', 'innerGlow')).toEqual({ id: 'a', kind: 'innerGlow', color: '#ffffbe', choke: 0, ...shared })
    expect(createLayerStyle('a', 'bevel')).toEqual({ id: 'a', kind: 'bevel', color: '#ffffff', spread: 0, ...shared })
    expect(createLayerStyle('a', 'stroke')).toEqual({ id: 'a', kind: 'stroke', color: '#ffffff', spread: 0, ...shared })
  })

  it('sends addLayerStyle for a new style and refuses a second style of the same kind', async () => {
    const { sent } = await openSession([makeTimelineVideoItem({ id: 'v1', trackId: 't1' })])

    expect(addLayerStyle('v1', 'dropShadow')).toBe('ds-1')
    expect(addLayerStyle('v1', 'dropShadow')).toBeNull()
    await useSessionStore.getState().flush()

    expect(sent).toEqual([
      { op: 'addLayerStyle', composition_id: null, item_id: 'v1', style_id: 'ds-1', kind: 'dropShadow' },
    ])
    expect(useItemsStore.getState().itemById.v1?.layerStyles).toEqual([createLayerStyle('ds-1', 'dropShadow')])
  })

  it('upserts the whole item when a style parameter changes, with Rust clamps and colour form', async () => {
    const style = createLayerStyle('ds-1', 'dropShadow')
    const { sent } = await openSession([makeTimelineVideoItem({ id: 'v1', trackId: 't1', layerStyles: [style] })])

    updateLayerStyle('v1', 'ds-1', { distance: 12, spread: 140, color: '#FF000080' })
    updateLayerStyle('v1', 'ds-1', { enabled: false })
    await useSessionStore.getState().flush()

    expect(sent).toHaveLength(2)
    expect(upsertedItem(sent[0], 'v1').layerStyles).toEqual([
      { ...style, distance: 12, spread: 100, color: '#ff000080' },
    ])
    expect(upsertedItem(sent[1], 'v1').layerStyles).toEqual([
      { ...style, distance: 12, spread: 100, color: '#ff000080', enabled: false },
    ])
  })

  it('writes the shared spread value under choke for the inner kinds', async () => {
    const style = createLayerStyle('ig-1', 'innerGlow')
    await openSession([makeTimelineVideoItem({ id: 'v1', trackId: 't1', layerStyles: [style] })])

    updateLayerStyle('v1', 'ig-1', { choke: 40 })

    expect(useItemsStore.getState().itemById.v1?.layerStyles).toEqual([{ ...style, choke: 40 }])
  })

  it('sends removeLayerStyle for a style without keyframes', async () => {
    const { sent } = await openSession([
      makeTimelineVideoItem({
        id: 'v1',
        trackId: 't1',
        layerStyles: [createLayerStyle('ds-1', 'dropShadow'), createLayerStyle('st-1', 'stroke')],
      }),
    ])

    removeLayerStyle('v1', 'ds-1')
    await useSessionStore.getState().flush()

    expect(sent).toEqual([{ op: 'removeLayerStyle', composition_id: null, item_id: 'v1', style_id: 'ds-1' }])
    expect(useItemsStore.getState().itemById.v1?.layerStyles).toEqual([createLayerStyle('st-1', 'stroke')])
  })

  it('removes a keyframed style and its lanes in one typed batch and one undo step', async () => {
    const { sent } = await openSession(
      [makeTimelineVideoItem({ id: 'v1', trackId: 't1', layerStyles: [createLayerStyle('ds-1', 'dropShadow')] })],
      [lane('v1', 'layerStyle:dropShadow:ds-1:distance')],
    )

    removeLayerStyle('v1', 'ds-1')
    await useSessionStore.getState().flush()

    expect(sent).toHaveLength(1)
    const sub = flattenCommands(sent[0])
    expect(sub.map((c) => c.op)).toEqual(['removeLayerStyle', 'setItemKeyframes'])
    expect(useItemsStore.getState().itemById.v1?.layerStyles).toBeUndefined()
    const kfCmd = sub[1] as Extract<EditorCommand, { op: 'setItemKeyframes' }>
    const kfPayload = kfCmd.keyframes_json ? (JSON.parse(kfCmd.keyframes_json) as { lanes?: unknown[] }) : null
    expect(kfPayload?.lanes ?? []).toEqual([])
    expect(useSessionStore.getState().undoDepth).toBe(1)
  })

  it('turns time remap on with a seconds value and off together with its lane', async () => {
    const { sent } = await openSession([compositionItem()], [lane('comp-item', 'timeRemap')])

    setTimeRemap('comp-item', 1.5)
    await useSessionStore.getState().flush()
    expect(sent[0]).toEqual({
      op: 'setTimeRemap',
      composition_id: null,
      item_id: 'comp-item',
      enabled: true,
      seconds: 1.5,
    })
    expect((useItemsStore.getState().itemById['comp-item'] as CompositionItem).timeRemap).toBe(1.5)

    setTimeRemap('comp-item', null)
    await useSessionStore.getState().flush()
    expect(sent).toHaveLength(2)
    expect(sent[1]).toEqual({
      op: 'setTimeRemap',
      composition_id: null,
      item_id: 'comp-item',
      enabled: false,
    })
    expect((useItemsStore.getState().itemById['comp-item'] as CompositionItem).timeRemap).toBeUndefined()
    expect(useKeyframesStore.getState().keyframesByItemId['comp-item']?.properties ?? []).toEqual([])
    expect(useSessionStore.getState().undoDepth).toBe(2)
  })

  it('ignores time remap on items that are not compositions', async () => {
    const { sent } = await openSession([makeTimelineVideoItem({ id: 'v1', trackId: 't1' })])

    setTimeRemap('v1', 2)
    await useSessionStore.getState().flush()

    expect(sent).toEqual([])
  })

  it('keeps layerStyles and timeRemap from the Rust projection through unrelated edits', async () => {
    const styles = [
      { ...createLayerStyle('ds-1', 'dropShadow'), distance: 9 },
      { ...createLayerStyle('ig-1', 'innerGlow'), choke: 25, color: '#ff00ff80' },
    ]
    const { sent } = await openSession([{ ...compositionItem(), layerStyles: styles, timeRemap: 2.25 }])
    projectSessionJsonToStores(
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1', order: 0 }],
          items: [{ ...compositionItem(), layerStyles: styles, timeRemap: 2.25 }],
        },
      }),
      useSessionStore.getState().displayMeta,
    )
    useSessionStore.getState().markSessionOpened(useSessionStore.getState().lastCommittedDoc!, 1)

    updateItem('comp-item', { from: 30 })
    updateItem('comp-item', { label: 'Renamed' })
    addEffect('comp-item', { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0.1 } })
    const effectId = useItemsStore.getState().itemById['comp-item']!.effects![0]!.id
    updateEffect('comp-item', effectId, {
      effect: { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0.4 } },
    })
    await useSessionStore.getState().flush()

    const patches = sent
      .filter((command) => command.op === 'patchItems')
      .map((command) => upsertedItem(command, 'comp-item'))
    expect(patches).toHaveLength(2)
    expect(patches[0]).toEqual({ id: 'comp-item', from: 30 })
    expect(patches[1]).toEqual({ id: 'comp-item', label: 'Renamed' })
    const effectCmds = sent.filter((command) => command.op === 'setItemEffects')
    expect(effectCmds).toHaveLength(2)
    const finalItem = useItemsStore.getState().itemById['comp-item'] as CompositionItem | undefined
    expect(finalItem?.from).toBe(30)
    expect(finalItem?.layerStyles).toEqual(styles)
    expect(finalItem?.timeRemap).toBe(2.25)
    expect(finalItem?.effects?.[0]?.effect).toMatchObject({
      type: 'gpu-effect',
      gpuEffectType: 'gpu-brightness',
      params: { amount: 0.4 },
    })
  })

  it('scopes the typed style ops to the sub-composition that holds the item', async () => {
    const titleItem = makeTimelineVideoItem({ id: 'title', trackId: 't1' })
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-1',
        name: 'Sub',
        tracks: [makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })],
        items: [titleItem],
        transitions: [],
        keyframes: [],
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 90,
      },
    ])
    useCompositionNavigationStore.setState({ activeCompositionId: 'comp-1' })
    useSessionStore.getState().setActiveContext('comp-1')
    const { sent } = await openSession([titleItem])

    const id = addLayerStyle('title', 'outerGlow')
    expect(id).toBe('og-1')
    removeLayerStyle('title', 'og-1')
    await useSessionStore.getState().flush()

    expect(sent).toEqual([
      { op: 'addLayerStyle', composition_id: 'comp-1', item_id: 'title', style_id: 'og-1', kind: 'outerGlow' },
      { op: 'removeLayerStyle', composition_id: 'comp-1', item_id: 'title', style_id: 'og-1' },
    ])
    useCompositionNavigationStore.setState({ activeCompositionId: null })
    useSessionStore.getState().setActiveContext(null)
  })
})

describe('layer style and time remap keyframe lanes', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-lanes',
      name: 'Lanes',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30 },
    })
  })

  const DISTANCE = 'layerStyle:dropShadow:ds-1:distance'

  function keyframeLanes(command: EditorCommand | undefined): Array<{ property: string; keyframes: Array<{ frame: number; value: number }> }> {
    return flattenCommands(command)
      .filter((c): c is Extract<EditorCommand, { op: 'setItemKeyframes' }> => c.op === 'setItemKeyframes')
      .flatMap((c) => {
        if (!c.keyframes_json) return []
        const parsed = JSON.parse(c.keyframes_json) as {
          lanes?: Array<{ property: string; keyframes: Array<{ frame: number; value: number }> }>
        }
        return parsed.lanes ?? []
      })
  }

  it('sends the lane keys verbatim and projects them back to the same properties', async () => {
    const { sent } = await openSession([
      makeTimelineVideoItem({ id: 'v1', trackId: 't1', layerStyles: [createLayerStyle('ds-1', 'dropShadow')] }),
      compositionItem({ trackId: 't1', from: 60, timeRemap: 0.5 }),
    ])

    addKeyframes([
      { itemId: 'v1', property: DISTANCE, frame: 4, value: 9 },
      { itemId: 'comp-item', property: 'timeRemap', frame: 2, value: 1.5 },
    ])
    await useSessionStore.getState().flush()

    const lanes = sent.flatMap((command) => keyframeLanes(command))
    expect(lanes.map((entry) => entry.property).sort()).toEqual([DISTANCE, 'timeRemap'])

    projectSessionJsonToStores(
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [{ id: 't1', order: 0 }],
          items: [{ ...compositionItem({ timeRemap: 0.5 }), trackId: 't1' }],
          keyframes: [
            { itemId: 'comp-item', lanes: [{ property: 'timeRemap', keyframes: [{ frame: 2, value: 1.5 }] }] },
          ],
        },
      }),
      useSessionStore.getState().displayMeta,
    )
    const projected = useKeyframesStore.getState().keyframesByItemId['comp-item']
    expect(projected?.properties.map((entry) => [entry.property, entry.keyframes.map((k) => k.value)])).toEqual([
      ['timeRemap', [1.5]],
    ])
  })

  it('keyframes a style edit at the playhead when its lane has keys, and stores it otherwise', async () => {
    const style = createLayerStyle('ds-1', 'dropShadow')
    await openSession([makeTimelineVideoItem({ id: 'v1', trackId: 't1', from: 10, layerStyles: [style] })], [
      lane('v1', DISTANCE),
    ])
    const item = useItemsStore.getState().itemById.v1!

    usePlaybackStore.setState({ currentFrame: 30 })
    commitLayerStyleNumber(item, style, 'distance', 700)
    commitLayerStyleNumber(item, style, 'size', 40)
    // Off the clip no key can be set, and its keys would hide a stored value.
    usePlaybackStore.setState({ currentFrame: 5 })
    commitLayerStyleNumber(item, style, 'distance', 90)

    const distanceLane = useKeyframesStore
      .getState()
      .keyframesByItemId.v1?.properties.find((entry) => entry.property === DISTANCE)
    expect(distanceLane?.keyframes.map((k) => [k.frame, k.value])).toEqual([
      [0, 3],
      [20, 700],
    ])
    expect(useItemsStore.getState().itemById.v1?.layerStyles).toEqual([{ ...style, size: 40 }])
  })

  it('writes the clamped value a style lane will hold', async () => {
    const style = createLayerStyle('ig-1', 'innerGlow')
    await openSession([makeTimelineVideoItem({ id: 'v1', trackId: 't1', layerStyles: [style] })], [
      lane('v1', 'layerStyle:innerGlow:ig-1:choke'),
    ])
    const item = useItemsStore.getState().itemById.v1!

    usePlaybackStore.setState({ currentFrame: 5 })
    commitLayerStyleNumber(item, style, 'choke', 250)

    const chokeLane = useKeyframesStore
      .getState()
      .keyframesByItemId.v1?.properties.find((entry) => entry.property === 'layerStyle:innerGlow:ig-1:choke')
    expect(chokeLane?.keyframes.at(-1)).toMatchObject({ frame: 5, value: 100 })
  })

  it("stores the picker's colours, opaque ones as six digits, and sends nothing for a colour already stored", async () => {
    const { sent } = await openSession([
      makeTimelineVideoItem({ id: 'v1', trackId: 't1', layerStyles: [createLayerStyle('bv-1', 'bevel')] }),
    ])
    const stored = () => useItemsStore.getState().itemById.v1?.layerStyles?.[0]

    updateLayerStyle('v1', 'bv-1', { color: '#00FF00FF' })
    updateLayerStyle('v1', 'bv-1', { secondaryColor: '#33669980' })
    await useSessionStore.getState().flush()
    expect(stored()).toMatchObject({ color: '#00ff00', secondaryColor: '#33669980' })
    const commandsBefore = sent.length
    const undoBefore = useSessionStore.getState().undoDepth

    updateLayerStyle('v1', 'bv-1', { color: '#00ff00' })
    updateLayerStyle('v1', 'bv-1', { color: '#00FF00FF' })
    updateLayerStyle('v1', 'bv-1', { secondaryColor: '#33669980' })
    await useSessionStore.getState().flush()
    expect(sent.length).toBe(commandsBefore)
    expect(useSessionStore.getState().undoDepth).toBe(undoBefore)
  })

  it('keyframes a nested time edit when the timeRemap lane has keys, clamped to the composition', async () => {
    await openSession([compositionItem({ timeRemap: 0.5 })], [lane('comp-item', 'timeRemap')])
    const item = useItemsStore.getState().itemById['comp-item'] as CompositionItem
    const composition = { fps: 30, durationInFrames: 61 }

    commitTimeRemapSeconds(item, composition, 9, useKeyframesStore.getState().keyframesByItemId['comp-item'], 12)

    const remapLane = useKeyframesStore.getState().keyframesByItemId['comp-item']?.properties[0]
    expect(remapLane?.keyframes.at(-1)).toMatchObject({ frame: 12, value: 2 })
    expect((useItemsStore.getState().itemById['comp-item'] as CompositionItem).timeRemap).toBe(0.5)
  })

  it('stores a nested time edit when the timeRemap lane is empty', async () => {
    await openSession([compositionItem({ timeRemap: 0.5 })])
    const item = useItemsStore.getState().itemById['comp-item'] as CompositionItem

    commitTimeRemapSeconds(item, { fps: 30, durationInFrames: 300 }, 3.2, undefined, 12)
    await useSessionStore.getState().flush()

    expect((useItemsStore.getState().itemById['comp-item'] as CompositionItem).timeRemap).toBe(3.2)
  })
})
