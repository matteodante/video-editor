import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import {
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
} from '../test-helpers'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore } from './compositions-store'
import { useItemsStore } from './items-store'
import { useMediaDependencyStore } from './media-dependency-store'
import { useSequencesStore } from './sequences-store'

const holder = (compositionId: string): TimelineItem => ({
  id: `holds-${compositionId}`,
  type: 'composition',
  trackId: 'v1',
  from: 0,
  durationInFrames: 60,
  label: compositionId,
  compositionId,
  compositionWidth: 1920,
  compositionHeight: 1080,
})
const composition = (id: string, items: TimelineItem[], editorKind: 'sequence' | 'composite-2d') => ({
  id,
  name: id,
  editorKind,
  tracks: [makeTimelineTrack({ id: 'v1', name: 'V1', order: 0 })],
  items,
  transitions: [],
  keyframes: [],
  fps: 30,
  width: 1920,
  height: 1080,
  durationInFrames: 60,
})
const open = (id: string) => useCompositionNavigationStore.getState().enterComposition(id, id)
const path = () => useCompositionNavigationStore.getState().breadcrumbs.map((step) => step.compositionId)

beforeEach(() => {
  resetTimelineCompositionTestState()
  useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', order: 0 })])
  useItemsStore
    .getState()
    .setItems([makeTimelineVideoItem({ trackId: 'v1', mediaId: 'film-media' }), holder('outer'), holder('other')])
  useCompositionsStore.getState().setCompositions([
    composition('outer', [holder('inner')], 'composite-2d'),
    composition('inner', [], 'composite-2d'),
    composition('other', [], 'composite-2d'),
    composition('reel', [holder('inner')], 'sequence'),
  ])
  useSequencesStore.getState().setTopLevelSequenceIds(['reel'])
})
afterEach(resetTimelineCompositionTestState)

describe('the path of the open composition', () => {
  it('grows through nested compositions', () => {
    open('outer')
    open('inner')
    expect(path()).toEqual([null, 'outer', 'inner'])
  })

  it('starts again at the film for one the open composition does not hold', () => {
    open('outer')
    open('other')
    expect(path()).toEqual([null, 'other'])
  })

  it('stays in an open sequence only for what the sequence holds', () => {
    useCompositionNavigationStore.getState().switchToSequence('reel')
    open('inner')
    expect(path()).toEqual(['reel', 'inner'])
    open('other')
    expect(path()).toEqual([null, 'other'])
  })
})

it('counts the media of the film while a composition is open', () => {
  open('outer')
  open('inner')
  expect(useMediaDependencyStore.getState().mediaIds).toContain('film-media')
})
