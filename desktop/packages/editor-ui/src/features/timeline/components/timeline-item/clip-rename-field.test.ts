import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineItemsTestState,
} from '../../test-helpers'
import { useItemsStore } from '../../stores/items-store'
import { useSessionStore } from '../../stores/session-store'
import { useEditorStore } from '@/shared/state/editor'
import { setLeftOutOfExport } from './clip-edit-menu-items'
import { renameClip } from './clip-rename-field'

const lock = (trackId: string) => {
  const { tracks, setTracks } = useItemsStore.getState()
  setTracks(tracks.map((track) => (track.id === trackId ? { ...track, locked: true } : track)))
}
const labelOf = (id: string) => useItemsStore.getState().itemById[id]?.label

describe('renameClip', () => {
  beforeEach(() => {
    useEditorStore.setState({ linkedSelectionEnabled: true })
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

  it('leaves the sound alone when it is not edited together, or locked', async () => {
    useEditorStore.setState({ linkedSelectionEnabled: false })
    renameClip('shot', 'Opening')
    await useSessionStore.getState().flush()
    expect(['shot', 'sound'].map(labelOf)).toEqual(['Opening', 'Shot'])

    useEditorStore.setState({ linkedSelectionEnabled: true })
    lock('a1')
    renameClip('shot', 'Closing')
    await useSessionStore.getState().flush()
    expect(['shot', 'sound'].map(labelOf)).toEqual(['Closing', 'Shot'])
  })

  it('leaves a clip on a locked track in the export', async () => {
    lock('a1')
    await useSessionStore.getState().flush()
    const apply = vi.spyOn(window.editorHost!.session!, 'applyCommand')
    setLeftOutOfExport(['shot', 'sound'], true)
    await useSessionStore.getState().flush()
    const sent = JSON.stringify(apply.mock.calls)
    expect(sent).toContain('shot')
    expect(sent).not.toContain('sound')
  })
})
