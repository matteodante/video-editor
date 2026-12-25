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
import { toggleItemsEnabled } from './item-link-reverse-actions'
import { updateTracks } from './track-actions'

const isEnabled = (id: string) => useItemsStore.getState().itemById[id]?.enabled !== false

describe('toggleItemsEnabled', () => {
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
      makeTimelineVideoItem({ id: 'other', trackId: 'v1', from: 100, durationInFrames: 60 }),
    ])
    useSessionStore.getState().clearHistory()
    installTestSessionBridge()
  })

  it('disables and re-enables a clip with its linked audio in one undo step', async () => {
    const depth = useSessionStore.getState().undoDepth
    toggleItemsEnabled(['shot'])
    await useSessionStore.getState().flush()
    expect([isEnabled('shot'), isEnabled('sound'), isEnabled('other')]).toEqual([false, false, true])
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)

    // Toggling again re-enables both.
    toggleItemsEnabled(['shot'])
    await useSessionStore.getState().flush()
    expect([isEnabled('shot'), isEnabled('sound')]).toEqual([true, true])

    // Undo brings back disabled, second undo restores initial enabled state.
    await useSessionStore.getState().undo()
    expect([isEnabled('shot'), isEnabled('sound')]).toEqual([false, false])
    await useSessionStore.getState().undo()
    expect([isEnabled('shot'), isEnabled('sound')]).toEqual([true, true])
  })

  it('skips clips on locked tracks while still toggling unlocked companions', async () => {
    updateTracks(new Set(['a1']), { locked: true })
    await useSessionStore.getState().flush()
    toggleItemsEnabled(['shot'])
    await useSessionStore.getState().flush()
    expect([isEnabled('shot'), isEnabled('sound')]).toEqual([false, true])
  })

  it('does not record an undo step when every targeted clip is on a locked track', async () => {
    updateTracks(new Set(['v1', 'a1']), { locked: true })
    await useSessionStore.getState().flush()
    const depth = useSessionStore.getState().undoDepth
    toggleItemsEnabled(['shot'])
    await useSessionStore.getState().flush()
    expect([isEnabled('shot'), isEnabled('sound')]).toEqual([true, true])
    expect(useSessionStore.getState().undoDepth).toBe(depth)
  })
})
