import { beforeEach, describe, expect, it, vi } from 'vitest'
import { useSelectionStore } from '@/shared/state/selection'
import type { TextItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useKeyframeSelectionStore } from '../keyframe-selection-store'
import { reconcileTimelineSelection } from '../session-projection'
import { removeItems } from './item-move-delete-actions'
import { useSessionStore } from '../session-store'
import { installTestSessionBridge } from '../../test-helpers'
import { useTransitionsStore } from '../transitions-store'
import { setTracks } from './track-actions'
import { getEmptyTrackIdsForRemoval, getRemovableTrackIds } from '../../utils/track-removal'

function makeVideo(id: string, trackId: string): VideoItem {
  return {
    id,
    type: 'video',
    trackId,
    from: 0,
    durationInFrames: 60,
    label: id,
    mediaId: 'm1',
    src: 'blob:test',
  }
}

function makeText(id: string, trackId: string): TextItem {
  return {
    id,
    type: 'text',
    trackId,
    from: 0,
    durationInFrames: 60,
    label: id,
    text: 'Hello',
    color: '#ffffff',
  }
}

describe('track-actions setTracks', () => {
  beforeEach(() => {
    useSelectionStore.getState().clearSelection()
    useKeyframeSelectionStore.getState().clearSelection()
    const v1: TimelineTrack = {
      id: 'track-v1',
      name: 'V1',
      kind: 'video',
      order: 0,
      height: 64,
      locked: false,
      visible: true,
      muted: false,
      solo: false,
      items: [],
    }
    const v2: TimelineTrack = {
      id: 'track-v2',
      name: 'V2',
      kind: 'video',
      order: 1,
      height: 64,
      locked: false,
      visible: true,
      muted: false,
      solo: false,
      items: [],
    }
    useItemsStore.getState().setTracks([v1, v2])
    useItemsStore.getState().setItems([makeText('txt-1', 'track-v1'), makeVideo('vid-1', 'track-v2')])
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'txt-1',
        properties: [{ property: 'opacity', keyframes: [{ id: 'k1', frame: 0, value: 1, easing: 'linear' }] }],
      },
      {
        itemId: 'vid-1',
        properties: [{ property: 'opacity', keyframes: [{ id: 'k2', frame: 0, value: 1, easing: 'linear' }] }],
      },
    ])
    useTransitionsStore.getState().setTransitions([
      {
        id: 'tr-1',
        type: 'crossfade',
        presentation: 'fade',
        timing: 'linear',
        leftClipId: 'txt-1',
        rightClipId: 'vid-1',
        trackId: 'track-v1',
        durationInFrames: 10,
      },
    ])
    useSelectionStore.getState().selectItems(['txt-1', 'vid-1'])
    useSessionStore.getState().clearHistory()
    installTestSessionBridge()
  })

  it('drops an undone track as paste target without losing selected clips on surviving tracks', async () => {
    const original = useItemsStore.getState().tracks
    const added = { ...original[0]!, id: 'new-track', order: -1 }
    setTracks([added, ...original])
    await useSessionStore.getState().flush()
    useSelectionStore.getState().setActiveTrack(added.id)
    useSelectionStore.getState().selectItems(['vid-1'])

    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().tracks.map(t => t.id)).toEqual(['track-v1', 'track-v2'])
    expect(useSelectionStore.getState()).toMatchObject({
      activeTrackId: 'track-v2', selectedTrackId: 'track-v2', selectedTrackIds: ['track-v2'],
      selectionType: 'item', selectedItemIds: ['vid-1'],
    })
  })

  it('cannot prune the track and clip being restored by an in-flight undo', async () => {
    const [video, other] = useItemsStore.getState().tracks
    setTracks([video!])
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().itemById['vid-1']).toBeUndefined()

    const undo = useSessionStore.getState().undo()
    // Both actions use the still visible single-track snapshot.
    setTracks([{ ...video!, muted: true }])
    setTracks([{ ...video!, locked: true }])
    await undo
    await useSessionStore.getState().flush()

    expect(useItemsStore.getState().tracks.map(t => t.id)).toEqual([video!.id, other!.id])
    expect(useItemsStore.getState().itemById['vid-1']?.trackId).toBe(other!.id)
    const snapshot = JSON.parse(await window.editorHost!.session!.projectJson())
    expect(snapshot.timeline.items.map((item: VideoItem) => item.id)).toContain('vid-1')
  })

  it('does not reapply a refused deletion through a queued mute or lock', async () => {
    const [video, other] = useItemsStore.getState().tracks
    const apply = vi.spyOn(window.editorHost!.session!, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: removal refused ({"error":"invalid"})'),
    )
    setTracks([video!])
    setTracks([{ ...video!, muted: true }])
    setTracks([{ ...video!, locked: true }])
    await useSessionStore.getState().flush()
    expect(apply).toHaveBeenCalledTimes(1)
    expect(useItemsStore.getState().itemById['vid-1']?.trackId).toBe(other!.id)
    expect(useItemsStore.getState().tracks).toHaveLength(2)
    expect(useSessionStore.getState().undoEntries).toHaveLength(0)
  })

  it('discards a track snapshot captured while the engine is still rolling back a refusal', async () => {
    const bridge = window.editorHost!.session!
    const apply = vi.spyOn(bridge, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: removal refused ({"error":"invalid"})'),
    )
    const read = bridge.snapshot!.bind(bridge)
    const [video, other] = useItemsStore.getState().tracks
    const snapshot = vi.spyOn(bridge, 'snapshot').mockImplementationOnce(async (id) => {
      // The refused track is still absent while the snapshot IPC is in flight.
      setTracks([{ ...video!, muted: true }])
      return read(id)
    })
    setTracks([video!])
    await useSessionStore.getState().flush()
    expect(snapshot).toHaveBeenCalled()
    expect(apply).toHaveBeenCalledTimes(1)
    expect(useItemsStore.getState().itemById['vid-1']?.trackId).toBe(other!.id)
    expect(useSessionStore.getState().undoEntries).toHaveLength(0)
    setTracks([{ ...video!, muted: true }, other!])
    await useSessionStore.getState().flush()
    expect(apply).toHaveBeenCalledTimes(2)
    expect(useItemsStore.getState().tracks[0]?.muted).toBe(true)
  })

  it('keeps the active track as primary when a different selected track disappears', () => {
    const selection = useSelectionStore.getState()
    selection.selectTracks(['track-v1', 'gone', 'track-v2'])
    selection.selectTracks(['track-v2'], true)
    reconcileTimelineSelection()
    expect(useSelectionStore.getState()).toMatchObject({
      activeTrackId: 'track-v2', selectedTrackId: 'track-v2', selectedTrackIds: ['track-v1', 'track-v2'],
    })
  })

  it('protects locked tracks and the last track in single, bulk and empty-track deletion', () => {
    const [video, audio] = useItemsStore.getState().tracks
    const tracks = [video!, { ...audio!, locked: true }]
    expect(getRemovableTrackIds(tracks, [audio!.id])).toEqual([])
    expect(getRemovableTrackIds(tracks, [video!.id, audio!.id, 'stale'])).toEqual([video!.id])
    expect(getEmptyTrackIdsForRemoval(tracks, {}, video!.id)).toEqual([video!.id])
    expect(getRemovableTrackIds([video!], [video!.id])).toEqual([])
  })

  it('preserves locked group children during bulk track and item deletion', async () => {
    const [v1, v2] = useItemsStore.getState().tracks
    const tracks = [
      { ...v1!, id: 'group', isGroup: true, locked: true },
      { ...v1!, parentTrackId: 'group' }, v2!,
    ]
    setTracks(tracks)
    await useSessionStore.getState().flush()
    expect(getRemovableTrackIds(tracks, ['group', v1!.id, v2!.id])).toEqual([v2!.id])
    expect(getEmptyTrackIdsForRemoval(tracks, {}, v2!.id)).toEqual([v2!.id])
    removeItems(['txt-1', 'vid-1'])
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().items.map(i => i.id)).toEqual(['txt-1'])
  })

  it('prunes stale keyframe shortcuts and lanes independently of clip and track selection', () => {
    const { selectKeyframes } = useKeyframeSelectionStore.getState()
    const valid = { itemId: 'vid-1', property: 'y', keyframeId: 'point:y' } as const
    useKeyframesStore.getState().setKeyframes([{
      itemId: 'vid-1', properties: [],
      vectorProperties: [{ property: 'position', keyframes: [
        { id: 'point', frame: 3, value: { x: 2, y: 4 }, easing: 'linear' },
      ] }],
    }])
    selectKeyframes([valid, { ...valid, property: 'opacity', keyframeId: 'gone' }])
    useSelectionStore.setState({
      expandedKeyframeLanes: new Set(['vid-1', 'gone']), activeTrackId: 'track-v1',
      selectedTrackId: null, selectedTrackIds: [],
    })
    reconcileTimelineSelection()
    expect(useKeyframeSelectionStore.getState().selectedKeyframes).toEqual([valid])
    expect(useSelectionStore.getState().expandedKeyframeLanes).toEqual(new Set(['vid-1']))
    expect(useSelectionStore.getState().selectedTrackIds).toEqual([])
    expect(useSelectionStore.getState().selectedTrackId).toBeNull()
    useKeyframesStore.getState().setKeyframes([])
    reconcileTimelineSelection()
    expect(useKeyframeSelectionStore.getState().selectedKeyframes).toEqual([])
  })

  it('keeps only surviving targets after redoing a multi-track deletion', async () => {
    setTracks(useItemsStore.getState().tracks.filter(t => t.id === 'track-v2'))
    await useSessionStore.getState().undo()
    useSelectionStore.getState().selectTracks(['track-v1', 'track-v2'])
    await useSessionStore.getState().redo()
    expect(useSelectionStore.getState()).toMatchObject({
      activeTrackId: 'track-v2', selectedTrackId: 'track-v2', selectedTrackIds: ['track-v2'],
    })
  })

  it('clears a transition when its track is removed or another track is selected', async () => {
    useSelectionStore.getState().selectTransition('tr-1')
    useSelectionStore.getState().selectTrack('track-v2')
    expect(useSelectionStore.getState().selectedTransitionId).toBeNull()
    useSelectionStore.getState().selectTransition('tr-1')
    setTracks(useItemsStore.getState().tracks.filter(t => t.id === 'track-v2'))
    await useSessionStore.getState().flush()
    expect(useSelectionStore.getState().selectedTransitionId).toBeNull()
  })

  it('removes orphaned items, keyframes, transitions, and selection when a track is deleted and restores them on undo', async () => {
    const surviving = useItemsStore.getState().tracks.filter((t) => t.id === 'track-v2')
    setTracks(surviving)

    expect(useItemsStore.getState().tracks.map((t) => t.id)).toEqual(['track-v2'])
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['vid-1'])
    expect(useKeyframesStore.getState().keyframes.map((k) => k.itemId)).toEqual(['vid-1'])
    expect(useTransitionsStore.getState().transitions).toEqual([])
    expect(useSelectionStore.getState().selectedItemIds).toEqual(['vid-1'])

    await useSessionStore.getState().undo()

    expect(useItemsStore.getState().tracks.map((t) => t.id)).toEqual(['track-v1', 'track-v2'])
    expect(useItemsStore.getState().items.map((i) => i.id).sort()).toEqual(['txt-1', 'vid-1'])
    expect(useKeyframesStore.getState().keyframes.map((k) => k.itemId).sort()).toEqual(['txt-1', 'vid-1'])
    expect(useTransitionsStore.getState().transitions.map((t) => t.id)).toEqual(['tr-1'])
  })
})
