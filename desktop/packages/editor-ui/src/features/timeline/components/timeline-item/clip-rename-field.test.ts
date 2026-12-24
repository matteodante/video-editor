import { beforeEach, describe, expect, it } from 'vitest'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineItemsTestState,
} from '../../test-helpers'
import { useItemsStore } from '../../stores/items-store'
import { useSessionStore } from '../../stores/session-store'
import { renameClip } from './clip-rename-field'

const labelOf = (id: string) => useItemsStore.getState().itemById[id]?.label

describe('renameClip', () => {
  beforeEach(() => {
    resetTimelineItemsTestState()
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
    const pair = { linkedGroupId: 'pair', durationInFrames: 60, label: 'Shot' }
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({ id: 'shot', trackId: 'v1', from: 0, ...pair }),
      makeTimelineAudioItem({ id: 'sound', trackId: 'a1', from: 0, ...pair }),
      makeTimelineVideoItem({ id: 'next', trackId: 'v1', from: 60, label: 'Next' }),
    ])
    useSessionStore.getState().clearHistory()
    installTestSessionBridge()
  })

  it('names the picture and its sound in one undo step', async () => {
    const depth = useSessionStore.getState().undoDepth
    renameClip('shot', 'Opening')
    await useSessionStore.getState().flush()
    expect(['shot', 'sound', 'next'].map(labelOf)).toEqual(['Opening', 'Opening', 'Next'])
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)
    await useSessionStore.getState().undo()
    expect(['shot', 'sound'].map(labelOf)).toEqual(['Shot', 'Shot'])
  })
})
