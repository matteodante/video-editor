import { beforeEach, describe, expect, it } from 'vitest'
import { useSelectionStore } from './store'

const state = () => useSelectionStore.getState()

describe('selecting a camera or a light', () => {
  beforeEach(() => state().clearSelection())

  it('gives up the clips, and a clip gives up the camera', () => {
    state().selectItems(['clip'])
    state().selectSceneObject({ kind: 'camera', id: 'eye' })
    expect(state().selectedItemIds).toEqual([])
    expect(state().selectionType).toBeNull()

    state().selectItems(['clip'])
    expect(state().selectedSceneObject).toBeNull()
  })

  it('ends with a click on nothing, a marker, a transition or a track', () => {
    for (const leave of [
      () => state().selectItems([]),
      () => state().selectMarker('m'),
      () => state().selectTransition('t'),
      () => state().selectTrack('v1'),
      () => state().clearItemSelection(),
    ]) {
      state().selectSceneObject({ kind: 'light', id: 'sun' })
      leave()
      expect(state().selectedSceneObject).toBeNull()
    }
  })
})
