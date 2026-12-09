import { beforeEach, describe, expect, it } from 'vitest'
import { useSelectionStore } from '@/shared/state/selection'
import type { TextItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useSessionStore } from '../session-store'
import { installTestSessionBridge } from '../../test-helpers'
import { useTransitionsStore } from '../transitions-store'
import { setTracks } from './track-actions'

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
