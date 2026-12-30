import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { usePlaybackStore } from '@/shared/state/playback'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useSessionStore } from './session-store'
import { projectSessionJsonToStores } from './session-projection'
import { openCompositionAsTab } from './actions/composition-navigation-actions'
import { setCompositionCanvasSettings } from './actions/composition-editor-actions'
import type { TimelineItem } from '@/types/timeline'
import {
  installTestSessionBridge,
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

describe('composition playhead mapping', () => {
  const nav = () => useCompositionNavigationStore.getState()
  const seek = (frame: number) => usePlaybackStore.getState().setCurrentFrame(frame)
  const position = () => [usePlaybackStore.getState().currentFrame, useTimelineSettingsStore.getState().fps]
  const timed = {
    ...holder('outer'), from: 10, durationInFrames: 40, sourceStart: 7,
    speed: 1.5, sourceFps: 12, sourceFrameOffset: { num: 1, den: 2 },
  }

  beforeEach(() => {
    useTimelineSettingsStore.getState().setFps(30)
    useCompositionsStore.getState().updateComposition('outer', { fps: 24 })
    useItemsStore.getState().setItems([timed])
  })

  afterEach(() => {
    useProjectStore.setState({ currentProject: null })
    useTimelineSettingsStore.getState().setFps(30)
    seek(0)
  })

  it('floors mixed rates at each level and restores the exact repeated parent frame', () => {
    useTimelineSettingsStore.getState().setFps(60)
    useItemsStore.getState().setItems([holder('outer')])
    seek(2)
    open('outer')
    expect(position()).toEqual([0, 24])
    open('inner')
    expect(position()).toEqual([0, 30])
    nav().navigateTo(0)
    expect(position()).toEqual([2, 60])
  })

  it('maps trim, speed, explicit source fps and fractional offset in both directions', () => {
    seek(14) // floor(7 + 1/2 + 4 * 1.5 * 12/30)
    nav().switchToSequence('outer')
    expect(position()).toEqual([9, 24])
    nav().switchToSequence(null)
    expect(position()).toEqual([14, 30]) // 13 shows the same picture
    nav().switchToSequence('outer')
    seek(10)
    nav().switchToSequence(null)
    expect(position()).toEqual([15, 30]) // first frame displaying 10
  })

  it('keeps the local frame when opening the nested sequence already being edited as a tab', () => {
    useCompositionsStore.getState().updateComposition('outer', { editorKind: 'sequence' })
    seek(13)
    open('outer')
    expect(position()).toEqual([9, 24])
    seek(12)
    openCompositionAsTab('outer')
    expect(path()).toEqual(['outer'])
    expect(position()).toEqual([12, 24])
    expect(nav().mainHolder?.currentFrame).toBe(18)
    nav().switchToSequence(null)
    expect(position()).toEqual([18, 30])
  })

  it('uses the exact fractional source anchor at an integer boundary', () => {
    useItemsStore.getState().setItems([{
      ...timed, sourceFps: 30, sourceFrameOffset: { num: 6, den: 11 }, speed: 5 / 11,
    }])
    seek(11) // floating-point addition gives 7.999999999999999
    open('outer')
    expect(position()).toEqual([8, 24])
    seek(9)
    nav().exitComposition()
    expect(position()).toEqual([14, 30])
  })

  it('keeps the active rate and frame across the first command in each scope', async () => {
    installTestSessionBridge()
    seek(12)
    open('outer')
    expect(position()).toEqual([8, 24])
    setCompositionCanvasSettings('outer', { width: 1280 })
    await useSessionStore.getState().flush()
    expect(useCompositionsStore.getState().getComposition('outer')?.width).toBe(1280)
    expect(position()).toEqual([8, 24])
    seek(10)
    nav().exitComposition()
    expect(position()).toEqual([15, 30])
    setCompositionCanvasSettings('outer', { width: 1920 })
    await useSessionStore.getState().flush()
    expect(position()).toEqual([15, 30])
  })

  it('returns through each nested rate when skipping breadcrumb levels', () => {
    seek(12)
    open('outer')
    open('inner')
    expect(position()).toEqual([10, 30])
    seek(15) // child 15 -> outer 12 -> root 18
    nav().navigateTo(0)
    expect(position()).toEqual([18, 30])
  })

  it('keeps the saved parent frame when entering outside the clip or with time remapping', () => {
    seek(50)
    open('outer')
    nav().exitComposition()
    expect(position()).toEqual([50, 30])
    useItemsStore.getState().setItems([{ ...timed, timeRemap: 1 } as TimelineItem])
    seek(14)
    open('outer')
    expect(position()).toEqual([0, 24])
    seek(20)
    nav().exitComposition()
    expect(position()).toEqual([14, 30])
  })

  it('restores the incoming root rate if a projection removes the open composition', () => {
    open('outer')
    projectSessionJsonToStores(JSON.stringify({
      id: 'test-project',
      metadata: { width: 1920, height: 1080, fps: 24 },
      timeline: { tracks: [], items: [], compositions: [] },
    }))
    expect(nav().activeCompositionId).toBeNull()
    expect(useTimelineSettingsStore.getState().fps).toBe(24)
  })

  it('uses the latest projected parent fps and frame after a rate change in another tab', async () => {
    installTestSessionBridge()
    seek(60) // outside the wrapper, preserve the two-second position
    nav().switchToSequence('outer')
    await useSessionStore.getState().dispatchCommand({ op: 'setProjectMetadata', fps: 60 })
    expect(position()).toEqual([0, 24])
    nav().switchToSequence(null)
    expect(position()).toEqual([120, 60])
    await useSessionStore.getState().dispatchCommand({ op: 'setProjectMetadata', fps: 30 })
  })
})
