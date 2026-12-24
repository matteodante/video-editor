import { beforeEach, describe, expect, it } from 'vitest'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineItemsTestState,
} from '../../test-helpers'
import { useItemsStore } from '../items-store'
import { useSessionStore } from '../session-store'
import { moveItemStart } from './item-start-actions'
import { updateTracks } from './track-actions'

const startOf = (id: string) => useItemsStore.getState().itemById[id]?.from

describe('moveItemStart', () => {
  beforeEach(() => {
    resetTimelineItemsTestState()
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
    const pair = { linkedGroupId: 'pair', durationInFrames: 60 }
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'shot', trackId: 'v1', from: 0, ...pair }),
      makeTimelineAudioItem({ id: 'sound', trackId: 'a1', from: 0, ...pair }),
      makeTimelineVideoItem({ id: 'next', trackId: 'v1', from: 200, durationInFrames: 100 }),
    ])
    useSessionStore.getState().clearHistory()
    installTestSessionBridge()
  })

  it('moves the clip and its sound in one undo step', async () => {
    const depth = useSessionStore.getState().undoDepth
    moveItemStart('shot', 90)
    await useSessionStore.getState().flush()
    expect([startOf('shot'), startOf('sound'), startOf('next')]).toEqual([90, 90, 200])
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)
    await useSessionStore.getState().undo()
    expect([startOf('shot'), startOf('sound')]).toEqual([0, 0])
  })

  it('stops at the nearest free place instead of covering or pushing a clip', async () => {
    moveItemStart('shot', 210)
    await useSessionStore.getState().flush()
    expect([startOf('shot'), startOf('sound'), startOf('next')]).toEqual([140, 140, 200])
  })

  it('leaves a clip on a locked track, and a clip already there, alone', async () => {
    updateTracks(new Set(['v1']), { locked: true })
    await useSessionStore.getState().flush()
    const depth = useSessionStore.getState().undoDepth
    moveItemStart('shot', 90)
    moveItemStart('sound', 0)
    await useSessionStore.getState().flush()
    expect(startOf('shot')).toBe(0)
    expect(useSessionStore.getState().undoDepth).toBe(depth)
  })
})
