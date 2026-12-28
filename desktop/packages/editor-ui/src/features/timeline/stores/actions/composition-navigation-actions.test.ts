import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { AudioItem, CompositionItem, TimelineItem } from '@/types/timeline'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { mainPreviewFor } from '@/shared/state/preview-bridge/main-preview'
import {
  makeTimelineTrack,
  resetTimelineCompositionTestState,
} from '../../test-helpers'
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { useCompositionsStore } from '../compositions-store'
import { useItemsStore } from '../items-store'
import { openComposition } from './composition-navigation-actions'

function makeCompClip(
  id: string,
  compositionId: string,
  from: number,
  durationInFrames: number,
  linkedGroupId?: string,
): CompositionItem {
  return {
    id,
    type: 'composition',
    trackId: 'v1',
    from,
    durationInFrames,
    label: 'Motion Precomp',
    compositionId,
    compositionWidth: 1920,
    compositionHeight: 1080,
    ...(linkedGroupId ? { linkedGroupId } : {}),
  }
}

function makeAudioWrapper(
  id: string,
  compositionId: string,
  from: number,
  durationInFrames: number,
  linkedGroupId?: string,
): AudioItem {
  return {
    id,
    type: 'audio',
    trackId: 'a1',
    from,
    durationInFrames,
    label: 'Motion Precomp',
    compositionId,
    src: '',
    ...(linkedGroupId ? { linkedGroupId } : {}),
  }
}

describe('openComposition duplicate composite-2d entryItemId preservation', () => {
  beforeEach(() => {
    resetTimelineCompositionTestState()
    useEditorStore.getState().setWorkspace('edit')
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
    const rootItems: TimelineItem[] = [
      makeCompClip('clipA', 'motion-comp', 10, 40, 'grp-a'),
      makeAudioWrapper('clipA-audio', 'motion-comp', 10, 40, 'grp-a'),
      makeCompClip('clipB', 'motion-comp', 100, 40, 'grp-b'),
      makeAudioWrapper('clipB-audio', 'motion-comp', 100, 40, 'grp-b'),
    ]
    useItemsStore.getState().setItems(rootItems)
    useCompositionsStore.getState().setCompositions([
      {
        id: 'motion-comp',
        name: 'Motion Precomp',
        editorKind: 'composite-2d',
        tracks: [makeTimelineTrack({ id: 'm1', name: 'Layer 1', order: 0 })],
        items: [],
        transitions: [],
        keyframes: [],
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 40,
      },
    ])
    // Place root playhead over clipB so clipA can only win if entryItemId is preserved.
    usePlaybackStore.getState().setCurrentFrame(110)
  })

  afterEach(() => {
    resetTimelineCompositionTestState()
  })

  it('preserves entryItemId for duplicate composite-2d precomps opened from Editing vs Sound timelines', () => {
    // 1. Open clipA from Editing workspace.
    useEditorStore.getState().setWorkspace('edit')
    openComposition('motion-comp', 'Motion Precomp', 'clipA')

    expect(useEditorStore.getState().workspace).toBe('motion')
    let nav = useCompositionNavigationStore.getState()
    expect(nav.activeCompositionId).toBe('motion-comp')
    expect(nav.breadcrumbs.at(-1)?.entryItemId).toBe('clipA')
    const viewA = mainPreviewFor(
      'motion-comp',
      nav.mainHolder!,
      30,
      useCompositionsStore.getState().compositionById,
      nav.breadcrumbs.flatMap((c) => (c.entryItemId ? [c.entryItemId] : [])),
    )
    expect(viewA?.first).toBe(10)

    // 2. Return to Sound workspace and open clipB via its linked audio wrapper.
    nav.switchToSequence(null)
    useEditorStore.getState().setWorkspace('audio')
    usePlaybackStore.getState().setCurrentFrame(20)
    openComposition('motion-comp', 'Motion Precomp', 'clipB-audio')

    expect(useEditorStore.getState().workspace).toBe('motion')
    nav = useCompositionNavigationStore.getState()
    expect(nav.activeCompositionId).toBe('motion-comp')
    expect(nav.breadcrumbs.at(-1)?.entryItemId).toBe('clipB')
    const viewB = mainPreviewFor(
      'motion-comp',
      nav.mainHolder!,
      30,
      useCompositionsStore.getState().compositionById,
      nav.breadcrumbs.flatMap((c) => (c.entryItemId ? [c.entryItemId] : [])),
    )
    expect(viewB?.first).toBe(100)

    // 3. Open clipA from Sound via its audio wrapper while playhead is over clipB.
    nav.switchToSequence(null)
    useEditorStore.getState().setWorkspace('audio')
    usePlaybackStore.getState().setCurrentFrame(115)
    openComposition('motion-comp', 'Motion Precomp', 'clipA-audio')

    nav = useCompositionNavigationStore.getState()
    expect(nav.breadcrumbs.at(-1)?.entryItemId).toBe('clipA')
    const viewAFromSound = mainPreviewFor(
      'motion-comp',
      nav.mainHolder!,
      30,
      useCompositionsStore.getState().compositionById,
      nav.breadcrumbs.flatMap((c) => (c.entryItemId ? [c.entryItemId] : [])),
    )
    expect(viewAFromSound?.first).toBe(10)

    // 4. Re-opening without entryItemId (e.g. Media panel) clears stale breadcrumb entryItemId.
    openComposition('motion-comp', 'Motion Precomp')
    nav = useCompositionNavigationStore.getState()
    expect(nav.breadcrumbs.at(-1)?.entryItemId).toBeUndefined()
    const viewByPlayhead = mainPreviewFor(
      'motion-comp',
      nav.mainHolder!,
      30,
      useCompositionsStore.getState().compositionById,
      nav.breadcrumbs.flatMap((c) => (c.entryItemId ? [c.entryItemId] : [])),
    )
    expect(viewByPlayhead?.first).toBe(100)

    // 5. Project switch / reset clears breadcrumbs and entryItemId cleanly.
    nav.resetToRoot()
    expect(useCompositionNavigationStore.getState().breadcrumbs).toEqual([
      { compositionId: null, label: 'Main Timeline' },
    ])
  })
})
