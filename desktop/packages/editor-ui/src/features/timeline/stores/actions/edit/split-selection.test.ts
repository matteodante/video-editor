import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import { useSelectionStore } from '@/shared/state/selection'
import {
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
} from '../../../test-helpers'
import { useItemsStore } from '../../items-store'
import { useSessionStore } from '../../session-store'
import { splitAllItemsAtFrame } from './split-actions'

const real = useSessionStore.getState()
const cut: string[][] = []
let beforeAnswer = () => {}

/** Two clips above each other, each 0-100. */
function seed(topLocked = false) {
  useItemsStore.getState().setTracks([
    makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 1 }),
    makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: 0, locked: topLocked }),
  ])
  useItemsStore.getState().setItems([
    makeTimelineVideoItem({ id: 'low', trackId: 'v1', durationInFrames: 100 }),
    makeTimelineVideoItem({ id: 'top', trackId: 'v2', durationInFrames: 100 }),
  ])
}

beforeEach(() => {
  resetTimelineCompositionTestState()
  cut.length = 0
  beforeAnswer = () => {}
  useSessionStore.setState({
    dispatchCommand: vi.fn(async (command: EditorCommand) => {
      if (command.op === 'splitItems') cut.push(JSON.parse(JSON.stringify(command.cuts)).map(({ itemId }: { itemId: string }) => itemId))
      beforeAnswer()
      return null
    }) as never,
  })
})
afterEach(() => {
  useSelectionStore.getState().clearSelection()
  useSessionStore.setState({ dispatchCommand: real.dispatchCommand })
  resetTimelineCompositionTestState()
})

describe('splitAllItemsAtFrame', () => {
  it('cuts the selected clip only, and every track without a selection there', async () => {
    seed()
    useSelectionStore.getState().selectItems(['top'])
    await splitAllItemsAtFrame(50)
    useSelectionStore.getState().clearSelection()
    await splitAllItemsAtFrame(50)
    expect(cut).toEqual([['top'], ['low', 'top']])
  })

  it('leaves the other tracks alone when the selected clip is locked', async () => {
    seed(true)
    useSelectionStore.getState().selectItems(['top'])
    expect(await splitAllItemsAtFrame(50)).toBe(0)
    expect(cut).toEqual([])
  })

  it('reads the selection when its turn comes, after the cut ahead moved it', async () => {
    seed()
    useSelectionStore.getState().selectItems(['top'])
    beforeAnswer = () => useSelectionStore.getState().selectItems(['low'])
    await Promise.all([splitAllItemsAtFrame(50), splitAllItemsAtFrame(70)])
    expect(cut).toEqual([['top'], ['low']])
  })
})
