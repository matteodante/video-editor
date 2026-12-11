import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it } from 'vitest'
import { EDITOR_LAYOUT } from '@/config/editor-layout'
import {
  HOTKEYS,
  findHotkeyConflicts,
  formatHotkeyBinding,
  getBrowserHostileHotkey,
  getHotkeyBindingFromEventData,
  type HotkeyKey,
} from '@/config/hotkeys'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { DEFAULT_TRACK_HEIGHT as SHARED_DEFAULT_TRACK_HEIGHT } from '@/shared/timeline/defaults'
import type { AudioItem, TimelineItem, TimelineTrack, VideoItem } from '@/types/timeline'
import {
  COMPACT_TRACK_HEIGHT,
  DEFAULT_TRACK_HEIGHT,
  MIN_TRACK_HEIGHT,
} from './constants'
import { TrackHeader } from './components/track-header'
import { TrackRowFrame } from './components/track-row-frame'
import {
  isTimelineMultiSelectModifier,
  resolveTimelineItemClickSelection,
  shouldSuppressTimelineItemClickAfterDrag,
} from './components/timeline-item/post-drag-click-guard'
import { duplicateSelectedTimelineItems } from './hooks/shortcuts/use-clipboard-shortcuts'
import { applyEasyEaseToKeyframes } from './stores/actions/keyframe-actions'
import { useItemsStore } from './stores/items-store'
import { useKeyframesStore } from './stores/keyframes-store'
import { useSessionStore } from './stores/session-store'
import { installTestSessionBridge } from './test-helpers'
import {
  findNearestAvailableGroupShift,
  resolveMultiItemVerticalTrackAssignments,
} from './utils/collision-utils'
import {
  resolveTimelineMarqueeSelectionIds,
  shouldSuppressTimelineContainerClick,
} from './utils/timeline-marquee-geometry'
import { clampTrackHeight } from './utils/track-resize'

function makeTrack(
  id: string,
  kind: 'video' | 'audio',
  order: number,
  height = DEFAULT_TRACK_HEIGHT,
  locked = false,
): TimelineTrack {
  return {
    id,
    name: `${kind === 'video' ? 'V' : 'A'}${order + 1}`,
    kind,
    order,
    height,
    locked,
    visible: true,
    muted: false,
    solo: false,
    items: [],
  }
}

function makeVideo(
  id: string,
  trackId: string,
  from: number,
  durationInFrames: number,
  linkedGroupId?: string,
): VideoItem {
  return {
    id,
    type: 'video',
    trackId,
    from,
    durationInFrames,
    label: id,
    mediaId: `media-${id}`,
    src: `blob:${id}`,
    linkedGroupId,
  }
}

function makeAudio(
  id: string,
  trackId: string,
  from: number,
  durationInFrames: number,
  linkedGroupId?: string,
): AudioItem {
  return {
    id,
    type: 'audio',
    trackId,
    from,
    durationInFrames,
    label: id,
    mediaId: `media-${id}`,
    src: `blob:${id}`,
    linkedGroupId,
  }
}

describe('AE timeline ergonomics: multi-select, rigid group drag, marquee, compact rows, and shortcuts', () => {
  beforeEach(() => {
    const v1 = makeTrack('track-v1', 'video', 0)
    const v2 = makeTrack('track-v2', 'video', 1)
    const a1 = makeTrack('track-a1', 'audio', 2)
    useItemsStore.getState().setTracks([v1, v2, a1])
    useItemsStore.getState().setItems([])
    useKeyframesStore.getState().setKeyframes([])
    useSelectionStore.getState().clearSelection()
    useSelectionStore.getState().setDragState(null)
    useSelectionStore.getState().setActiveTool('select')
    useEditorStore.getState().setLinkedSelectionEnabled(true)
    useSessionStore.getState().clearHistory()
  })

  it('recognizes Shift+click and Cmd/Ctrl+click and toggles/extends selection without clearing prior items', () => {
    const vA = makeVideo('vA', 'track-v1', 0, 30)
    const vB = makeVideo('vB', 'track-v1', 40, 30)
    const vC = makeVideo('vC', 'track-v1', 80, 30, 'lg-1')
    const aC = makeAudio('aC', 'track-a1', 80, 30, 'lg-1')
    const items: TimelineItem[] = [vA, vB, vC, aC]

    expect(isTimelineMultiSelectModifier({ ctrlKey: false, metaKey: false, shiftKey: true })).toBe(true)
    expect(isTimelineMultiSelectModifier({ ctrlKey: true, metaKey: false, shiftKey: false })).toBe(true)
    expect(isTimelineMultiSelectModifier({ ctrlKey: false, metaKey: true, shiftKey: false })).toBe(true)
    expect(isTimelineMultiSelectModifier({ ctrlKey: false, metaKey: false, shiftKey: false })).toBe(false)

    // Shift+click on vB extends existing selection [vA] -> [vA, vB]
    const afterShiftAdd = resolveTimelineItemClickSelection({
      selectedItemIds: ['vA'],
      targetIds: ['vB'],
      items,
      linkedSelectionEnabled: true,
      isMultiSelect: true,
    })
    expect(afterShiftAdd).toEqual(['vA', 'vB'])

    // Shift+click on vC expands linked audio aC too
    const afterLinkedExtend = resolveTimelineItemClickSelection({
      selectedItemIds: afterShiftAdd,
      targetIds: ['vC', 'aC'],
      items,
      linkedSelectionEnabled: true,
      isMultiSelect: true,
    })
    expect(afterLinkedExtend).toEqual(['vA', 'vB', 'vC', 'aC'])

    // Cmd/Ctrl+click or Shift+click on already-selected vB toggles only vB off
    const afterToggleOff = resolveTimelineItemClickSelection({
      selectedItemIds: afterLinkedExtend,
      targetIds: ['vB'],
      items,
      linkedSelectionEnabled: true,
      isMultiSelect: true,
    })
    expect(afterToggleOff).toEqual(['vA', 'vC', 'aC'])

    // Plain click replaces selection
    expect(
      resolveTimelineItemClickSelection({
        selectedItemIds: afterToggleOff,
        targetIds: ['vB'],
        items,
        linkedSelectionEnabled: true,
        isMultiSelect: false,
      }),
    ).toEqual(['vB'])

    // Jitter inside threshold does NOT suppress click; actual drag suppresses even pre-microtask
    expect(shouldSuppressTimelineItemClickAfterDrag('select', false, false)).toBe(false)
    expect(shouldSuppressTimelineItemClickAfterDrag('select', true, false)).toBe(true)
    expect(shouldSuppressTimelineItemClickAfterDrag('select', false, true)).toBe(true)
    expect(shouldSuppressTimelineItemClickAfterDrag('trim-edit', false, true)).toBe(true)
  })

  it('resolves rigid multi-clip group collisions as a whole without overlapping unselected clips or breaking relative offsets', () => {
    const unselected = makeVideo('u1', 'track-v1', 100, 50)
    // Group: A at [60, 100), B at [120, 160) on same track -> B collides with u1 [100, 150)
    // Nearest valid rigid shift is -60 (A->[0,40), B->[60,100)), whereas per-clip +30 would have pushed A into u1 [90,130)!
    const shift = findNearestAvailableGroupShift(
      [
        { id: 'A', proposedFrom: 60, durationInFrames: 40, trackId: 'track-v1' },
        { id: 'B', proposedFrom: 120, durationInFrames: 40, trackId: 'track-v1' },
      ],
      [unselected],
    )
    expect(shift).toBe(-60)

    // When backward shift would push min(from) < 0, group clamps >= 0 and shifts forward cleanly
    const forwardOnlyFromZero = findNearestAvailableGroupShift(
      [
        { id: 'A', proposedFrom: 10, durationInFrames: 40, trackId: 'track-v1' },
        { id: 'B', proposedFrom: 70, durationInFrames: 40, trackId: 'track-v1' },
      ],
      [makeVideo('u2', 'track-v1', 60, 30)],
    )
    expect(forwardOnlyFromZero).toBe(80) // A->[90,130), B->[150,190) — clears [60,90) for BOTH

    // Cross-track rigid collision on V1 and V2 simultaneously
    const multiTrackShift = findNearestAvailableGroupShift(
      [
        { id: 'A', proposedFrom: 50, durationInFrames: 40, trackId: 'track-v1' },
        { id: 'B', proposedFrom: 90, durationInFrames: 40, trackId: 'track-v2' },
      ],
      [
        makeVideo('u-v1', 'track-v1', 40, 40), // [40, 80)
        makeVideo('u-v2', 'track-v2', 100, 40), // [100, 140)
      ],
    )
    expect(multiTrackShift).toBe(-50) // A->[0,40), B->[40,80)
  })

  it('shifts multi-clip vertical track assignments cleanly across compatible tracks without squishing or crossing A/V kinds', () => {
    const v3 = makeTrack('track-v3', 'video', 0)
    const v2 = makeTrack('track-v2', 'video', 1)
    const v1 = makeTrack('track-v1', 'video', 2)
    const a1 = makeTrack('track-a1', 'audio', 3)
    const a2 = makeTrack('track-a2', 'audio', 4)
    const tracks = [v3, v2, v1, a1, a2]

    const itemTypeById = new Map<string, TimelineItem['type']>([
      ['vidTop', 'video'],
      ['vidBottom', 'video'],
      ['aud', 'audio'],
    ])

    // Dragging vidBottom (v1) up 2 tracks to v3 while vidTop is on v2 clamps delta to -1 so they don't squish onto v3
    const clampedUp = resolveMultiItemVerticalTrackAssignments({
      draggedItems: [
        { id: 'vidTop', initialTrackId: 'track-v2' },
        { id: 'vidBottom', initialTrackId: 'track-v1' },
      ],
      itemTypeById,
      tracks,
      itemsExcludingDragged: [],
      startTrackId: 'track-v1',
      targetAnchorTrackId: 'track-v3',
    })
    expect(clampedUp.get('vidTop')).toBe('track-v3')
    expect(clampedUp.get('vidBottom')).toBe('track-v2')

    // Dragging vidTop (v2) down to v1 when vidBottom is already on v1 (bordering a1 audio) prevents pushing vidBottom onto audio track a1
    const preventedAudioCross = resolveMultiItemVerticalTrackAssignments({
      draggedItems: [
        { id: 'vidTop', initialTrackId: 'track-v2' },
        { id: 'vidBottom', initialTrackId: 'track-v1' },
      ],
      itemTypeById,
      tracks,
      itemsExcludingDragged: [],
      startTrackId: 'track-v2',
      targetAnchorTrackId: 'track-v1',
    })
    expect(preventedAudioCross.get('vidTop')).toBe('track-v2')
    expect(preventedAudioCross.get('vidBottom')).toBe('track-v1')

    // Mixed selection: dragging video v1 -> v2 while audio a1 is also selected keeps audio safely on a1
    const mixedUp = resolveMultiItemVerticalTrackAssignments({
      draggedItems: [
        { id: 'vidBottom', initialTrackId: 'track-v1' },
        { id: 'aud', initialTrackId: 'track-a1' },
      ],
      itemTypeById,
      tracks,
      itemsExcludingDragged: [],
      startTrackId: 'track-v1',
      targetAnchorTrackId: 'track-v2',
    })
    expect(mixedUp.get('vidBottom')).toBe('track-v2')
    expect(mixedUp.get('aud')).toBe('track-a1')
  })

  it('supports Shift+marquee extend and suppresses trailing container click clearing', () => {
    const v1 = makeVideo('v1', 'track-v1', 0, 30)
    const v2 = makeVideo('v2', 'track-v1', 40, 30)
    const v3 = makeVideo('v3', 'track-v1', 80, 30, 'lg-3')
    const a3 = makeAudio('a3', 'track-a1', 80, 30, 'lg-3')
    const items: TimelineItem[] = [v1, v2, v3, a3]

    expect(
      resolveTimelineMarqueeSelectionIds({
        previousSelectedIds: ['v1'],
        intersectedIds: ['v2'],
        append: true,
        items,
        linkedSelectionEnabled: true,
      }),
    ).toEqual(['v1', 'v2'])

    // Shift+marquee over empty space keeps previous selection intact
    expect(
      resolveTimelineMarqueeSelectionIds({
        previousSelectedIds: ['v1'],
        intersectedIds: [],
        append: true,
        items,
        linkedSelectionEnabled: true,
      }),
    ).toEqual(['v1'])

    // Normal marquee replaces selection and expands linked items
    expect(
      resolveTimelineMarqueeSelectionIds({
        previousSelectedIds: ['v1'],
        intersectedIds: ['v3'],
        append: false,
        items,
        linkedSelectionEnabled: true,
      }),
    ).toEqual(['v3', 'a3'])

    // Trailing click after marquee (or synchronous marqueeJustFinished, or item-edge jitter, or Shift-click) does not clear
    expect(
      shouldSuppressTimelineContainerClick({
        marqueeWasActive: true,
        marqueeJustFinished: false,
        dragWasActive: false,
        scrubWasActive: false,
        pointerDownOnItem: false,
        shiftKey: false,
        metaKey: false,
        ctrlKey: false,
      }),
    ).toBe(true)

    expect(
      shouldSuppressTimelineContainerClick({
        marqueeWasActive: false,
        marqueeJustFinished: true,
        dragWasActive: false,
        scrubWasActive: false,
        pointerDownOnItem: false,
        shiftKey: false,
        metaKey: false,
        ctrlKey: false,
      }),
    ).toBe(true)

    expect(
      shouldSuppressTimelineContainerClick({
        marqueeWasActive: false,
        marqueeJustFinished: false,
        dragWasActive: false,
        scrubWasActive: false,
        pointerDownOnItem: true,
        shiftKey: false,
        metaKey: false,
        ctrlKey: false,
      }),
    ).toBe(true)

    expect(
      shouldSuppressTimelineContainerClick({
        marqueeWasActive: false,
        marqueeJustFinished: false,
        dragWasActive: false,
        scrubWasActive: false,
        pointerDownOnItem: false,
        shiftKey: false,
        metaKey: false,
        ctrlKey: false,
      }),
    ).toBe(false)
  })

  it('uses compact AE timeline density heights (26px min, 44px default) and renders TrackHeader cleanly at both heights', () => {
    expect(SHARED_DEFAULT_TRACK_HEIGHT).toBe(44)
    expect(DEFAULT_TRACK_HEIGHT).toBe(44)
    expect(MIN_TRACK_HEIGHT).toBe(26)
    expect(COMPACT_TRACK_HEIGHT).toBe(26)
    expect(EDITOR_LAYOUT.timelineTrackHeight).toBe(44)
    expect(EDITOR_LAYOUT.timelineHeaderHeight).toBe(30)
    expect(EDITOR_LAYOUT.timelineTracksHeaderHeight).toBe(24)
    expect(EDITOR_LAYOUT.timelineRulerHeight).toBe(24)
    expect(EDITOR_LAYOUT.timelineClipLabelRowHeight).toBe(20)
    expect(EDITOR_LAYOUT.timelineWaveformRowHeight).toBe(18)
    expect(EDITOR_LAYOUT.toolbarHeight).toBe(42)
    expect(EDITOR_LAYOUT.sidebarRailWidth).toBe(38)
    expect(EDITOR_LAYOUT.sidebarHeaderHeight).toBe(32)
    expect(EDITOR_LAYOUT.previewPadding).toBe(14)
    expect(EDITOR_LAYOUT.leftSidebarDefaultWidth).toBe(260)
    expect(EDITOR_LAYOUT.leftSidebarMinWidth).toBe(210)
    expect(EDITOR_LAYOUT.rightSidebarDefaultWidth).toBe(272)
    expect(EDITOR_LAYOUT.rightSidebarMinWidth).toBe(248)
    expect(clampTrackHeight(18)).toBe(26)
    expect(clampTrackHeight(26)).toBe(26)
    expect(clampTrackHeight(44)).toBe(44)

    const noop = () => {}
    const renderHeader = (height: number) =>
      renderToStaticMarkup(
        createElement(TrackHeader, {
          track: makeTrack('track-v1', 'video', 0, height),
          isActive: true,
          isSelected: false,
          canDeleteTrack: true,
          canDeleteEmptyTracks: false,
          onToggleLock: noop,
          onToggleSyncLock: noop,
          onToggleDisabled: noop,
          onToggleSolo: noop,
          onSelect: noop,
          onAddVideoTrack: noop,
          onAddAudioTrack: noop,
          onDeleteTrack: noop,
          onDeleteEmptyTracks: noop,
        }),
      )

    const html26 = renderHeader(26)
    expect(html26).toContain('height:26px')
    expect(html26).toContain('V1')
    expect(html26).toContain('width:18px;height:18px')

    const html44 = renderHeader(44)
    expect(html44).toContain('height:44px')
    expect(html44).toContain('V1')
    expect(html44).toContain('h-[21px]')

    const framedHtml = renderToStaticMarkup(
      createElement(
        TrackRowFrame,
        {
          onResizeMouseDown: noop,
          resizeHandleLabel: 'Resize V1 height',
          resizeHandlePosition: 'top',
        },
        createElement(TrackHeader, {
          track: makeTrack('track-v1', 'video', 0, 44),
          isActive: true,
          isSelected: false,
          canDeleteTrack: true,
          canDeleteEmptyTracks: false,
          onToggleLock: noop,
          onToggleSyncLock: noop,
          onToggleDisabled: noop,
          onToggleSolo: noop,
          onSelect: noop,
          onAddVideoTrack: noop,
          onAddAudioTrack: noop,
          onDeleteTrack: noop,
          onDeleteEmptyTracks: noop,
        }),
      ),
    )
    expect(framedHtml).toContain('flex flex-col')
    expect(framedHtml).toContain('aria-label="Resize V1 height"')
    expect(framedHtml).toContain('height:40px')
  })

  it('defines conflict-free AE shortcuts (mod+d duplicate, f9 Easy Ease) and executes each in one undo step', async () => {
    for (const key of Object.keys(HOTKEYS) as HotkeyKey[]) {
      expect(findHotkeyConflicts(HOTKEYS, HOTKEYS[key], key)).toEqual([])
    }
    expect(HOTKEYS.DUPLICATE_SELECTED).toBe('mod+d')
    expect(HOTKEYS.EASY_EASE_KEYFRAMES).toBe('f9')
    expect(getBrowserHostileHotkey(HOTKEYS.EASY_EASE_KEYFRAMES)).toBeNull()
    expect(formatHotkeyBinding('f9')).toBe('F9')
    expect(getHotkeyBindingFromEventData({ key: 'F9', code: 'F9' })).toBe('f9')

    // Duplicate selected items in one undo step while avoiding obstacles
    const bridge = installTestSessionBridge()
    const v1 = makeVideo('v1', 'track-v1', 0, 30)
    const obstacle = makeVideo('v-obs', 'track-v1', 40, 20)
    useItemsStore.getState().setItems([v1, obstacle])
    useSelectionStore.getState().selectItems(['v1'])
    bridge.syncCurrentDoc()

    const created = duplicateSelectedTimelineItems()
    expect(created).toHaveLength(1)
    expect(created[0]!.from).toBe(60) // clears obstacle [40, 60)
    expect(useItemsStore.getState().items).toHaveLength(3)
    expect(useSelectionStore.getState().selectedItemIds).toEqual([created[0]!.id])

    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().items.map((item) => item.id)).toEqual(['v1', 'v-obs'])

    // Apply Easy Ease (F9) to selected keyframes in one undo step
    useKeyframesStore.getState().setKeyframes([
      {
        itemId: 'v1',
        properties: [
          {
            property: 'opacity',
            keyframes: [{ id: 'kf-1', frame: 5, value: 0.5, easing: 'linear' }],
          },
        ],
        vectorProperties: [
          {
            property: 'position',
            keyframes: [{ id: 'vkf-1', frame: 5, value: { x: 10, y: 20 }, easing: 'linear' }],
          },
        ],
      },
    ])
    bridge.syncCurrentDoc()

    const updatedCount = applyEasyEaseToKeyframes([
      { itemId: 'v1', property: 'opacity', keyframeId: 'kf-1' },
      { itemId: 'v1', property: 'x', keyframeId: 'vkf-1' },
    ])
    expect(updatedCount).toBe(2)

    const kfItem = useKeyframesStore.getState().getKeyframesForItem('v1')!
    expect(kfItem.properties[0]!.keyframes[0]!.easing).toBe('ease-in-out')
    expect(kfItem.properties[0]!.keyframes[0]!.easingConfig?.type).toBe('cubic-bezier')
    expect(kfItem.vectorProperties?.[0]!.keyframes[0]!.easing).toBe('ease-in-out')

    await useSessionStore.getState().undo()
    const revertedItem = useKeyframesStore.getState().getKeyframesForItem('v1')!
    expect(revertedItem.properties[0]!.keyframes[0]!.easing).toBe('linear')
    expect(revertedItem.vectorProperties?.[0]!.keyframes[0]!.easing).toBe('linear')
  })
})
