import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, LayerLayout3d } from '@editor/host-bridge'
import { useItemsStore, useKeyframesStore, useSessionStore } from '@/features/preview/deps/timeline-store'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { commitTransform3d, transform3dEdit } from './layer3d-values'
import { createDefaultTransform3D, useScene3DViewportStore } from './scene3d-viewport-store'

const real = useSessionStore.getState()
const shown = createDefaultTransform3D(true)
const record = { transform3d: { is3d: true } }
const card = {
  id: 'card',
  type: 'shape',
  trackId: 't',
  from: 0,
  durationInFrames: 90,
  label: 'Card',
  transform: { width: 200, height: 100 },
} as unknown as TimelineItem

const sent: EditorCommand[][] = []
let confirm = () => {}

const edit = (from: Partial<typeof shown>, to: Partial<typeof shown>) =>
  commitTransform3d({
    item: card,
    record,
    shown: { ...shown, ...from },
    next: { ...shown, ...to },
    frame: 10,
    compositionId: undefined,
  })
const patches = () => sent.flat().map((command) => (command as { patch?: unknown }).patch)

beforeEach(() => {
  sent.length = 0
  const confirmed = new Promise<void>((resolve) => (confirm = resolve))
  useItemsStore.getState().setItems([card])
  useKeyframesStore.getState().setKeyframes([])
  useSessionStore.setState({
    flush: () => confirmed,
    submitTypedCommand: ((command: EditorCommand[]) => void sent.push(command)) as never,
  })
})
afterEach(() => {
  confirm()
  useSessionStore.setState({ flush: real.flush, submitTypedCommand: real.submitTypedCommand })
})

describe('commitTransform3d', () => {
  it('keeps an axis edited a moment ago, which the document does not show yet', () => {
    edit({}, { position: [10, 0, 0] })
    edit({ position: [10, 0, 0] }, { position: [10, 20, 0] })
    expect(patches()).toEqual([{ position: [10, 0, 0] }, { position: [10, 20, 0] }])
  })

  it('builds on the document again once the engine confirmed', async () => {
    edit({}, { position: [10, 0, 0] })
    confirm()
    await vi.waitFor(() => {
      sent.length = 0
      edit({}, { position: [0, 20, 0] })
      expect(patches()).toEqual([{ position: [0, 20, 0] }])
    })
  })

  it('forgets what an undo took back', () => {
    useSessionStore.setState({ redoDepth: 0 })
    edit({}, { position: [10, 0, 0] })
    useSessionStore.setState({ redoDepth: 1 })
    sent.length = 0
    edit({}, { position: [0, 20, 0] })
    expect(patches()).toEqual([{ position: [0, 20, 0] }])
    useSessionStore.setState({ redoDepth: 0 })
  })

  it('does not bring back a flat value that was just set to zero', () => {
    const moved = { ...card, transform: { ...card.transform, x: 100 } } as TimelineItem
    const at = (next: readonly [number, number, number], from: readonly [number, number, number]) =>
      commitTransform3d({
        item: moved,
        record,
        shown: { ...shown, position: from },
        next: { ...shown, position: next },
        frame: 10,
        compositionId: undefined,
      })
    at([0, 0, 0], [100, 0, 0])
    sent.length = 0
    at([0, 20, 0], [0, 0, 0])
    expect(patches()).toContainEqual({ position: [0, 20, 0] })
  })

  it('writes the anchor where the renderer reads it when the flat one is animated', () => {
    const keyframe = { id: 'k', frame: 0, value: 100, easing: 'linear' as const }
    useKeyframesStore
      .getState()
      .setKeyframes([
        { itemId: 'card', properties: [{ property: 'anchorX', keyframes: [keyframe] }] } as ItemKeyframes,
      ])
    edit({}, { anchor: [15, 0, 0] })
    expect(sent.flat().map((command) => command.op)).toEqual(['setItemKeyframes'])
    const lane = useKeyframesStore.getState().keyframesByItemId.card!.properties[0]!
    expect(lane.keyframes.map(({ frame, value }) => [frame, value])).toEqual([
      [0, 100],
      [10, 115],
    ])
  })

  it('takes the size from the engine for a clip that stores none', () => {
    const keyframe = { id: 'k', frame: 0, value: 960, easing: 'linear' as const }
    useKeyframesStore
      .getState()
      .setKeyframes([
        { itemId: 'card', properties: [{ property: 'anchorX', keyframes: [keyframe] }] } as ItemKeyframes,
      ])
    useScene3DViewportStore.setState({
      layoutsByItemId: { card: { id: 'card', size: [1920, 1080] } as unknown as LayerLayout3d },
    })
    commitTransform3d({
      item: { ...card, transform: undefined } as TimelineItem,
      record,
      shown,
      next: { ...shown, anchor: [15, 0, 0] },
      frame: 10,
      compositionId: undefined,
    })
    useScene3DViewportStore.setState({ layoutsByItemId: {} })
    const lane = useKeyframesStore.getState().keyframesByItemId.card!.properties[0]!
    expect(lane.keyframes[1]!.value).toBe(975)
  })

  it('shows the commands it stores, keys and stored values alike', () => {
    const eased = {
      easing: 'cubic-bezier' as const,
      easingConfig: { type: 'cubic-bezier' as const, bezier: { x1: 0.4, y1: 0, x2: 0.2, y2: 1 } },
    }
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'card',
        properties: [
          {
            property: 'z',
            keyframes: [
              { id: 'a', frame: 0, value: 0, ...eased },
              { id: 'b', frame: 40, value: 100, easing: 'linear' },
            ],
          },
          { property: 'rotationX', keyframes: [{ id: 'c', frame: 10, value: 5, easing: 'linear' }] },
        ],
      } as ItemKeyframes,
    ])
    const edit = transform3dEdit({
      item: card,
      record,
      shown,
      next: { ...shown, position: [10, 0, 30], rotation: [20, 0, 0] },
      frame: 10,
      compositionId: undefined,
    })
    expect(sent).toEqual([])
    edit.store()
    // Only the id of the new key differs.
    const plain = (commands: readonly EditorCommand[]) =>
      commands.map((command) =>
        command.op === 'setItemKeyframes'
          ? JSON.parse(command.keyframes_json!, (key, value) => (key === 'id' ? undefined : value))
          : command,
      )
    expect(edit.commands.map((command) => command.op)).toEqual(['setTransform3d', 'setItemKeyframes'])
    expect(plain(edit.commands)).toEqual(plain(sent.flat()))
  })
})
