import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { CompositionItem } from '@/types/timeline'
import { installTestSessionBridge, makeTimelineTrack } from '@/features/timeline/test-helpers'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  clampNestedTime,
  getNestedDurationSeconds,
  isTimeRemapEnabled,
  toggleTimeRemap,
} from './time-remap-utils'

function compItem(overrides: Partial<CompositionItem> = {}): CompositionItem {
  return {
    id: 'c1',
    type: 'composition',
    trackId: 't1',
    label: 'Nested',
    compositionId: 'comp-1',
    compositionWidth: 1920,
    compositionHeight: 1080,
    from: 100,
    durationInFrames: 120,
    ...overrides,
  }
}

describe('time remap bounds and activation state', () => {
  it('computes the last valid nested time and clamps within the composition', () => {
    const short = { fps: 30, durationInFrames: 31 }
    expect(getNestedDurationSeconds(short)).toBe(1)
    expect(getNestedDurationSeconds({ fps: 0, durationInFrames: 30 })).toBe(0)
    expect(getNestedDurationSeconds({ fps: 30, durationInFrames: 1 })).toBe(0)
    expect(clampNestedTime(-3, short)).toBe(0)
    expect(clampNestedTime(0.4, short)).toBe(0.4)
    expect(clampNestedTime(9, short)).toBe(1)
  })

  it('treats both stored timeRemap and a keyframe-only timeRemap lane as enabled', () => {
    const offItem = compItem()
    const keyframeOnly: ItemKeyframes = {
      itemId: 'c1',
      animationVersion: 2,
      properties: [
        {
          property: 'timeRemap',
          keyframes: [{ id: 'k0', frame: 0, value: 0.75, easing: 'linear' }],
        },
      ],
    }
    const unrelatedLane: ItemKeyframes = {
      itemId: 'c1',
      animationVersion: 2,
      properties: [
        {
          property: 'opacity',
          keyframes: [{ id: 'k1', frame: 0, value: 0.5, easing: 'linear' }],
        },
      ],
    }
    expect(isTimeRemapEnabled(offItem, undefined)).toBe(false)
    expect(isTimeRemapEnabled(offItem, unrelatedLane)).toBe(false)
    expect(isTimeRemapEnabled(compItem({ timeRemap: 0 }), undefined)).toBe(true)
    expect(isTimeRemapEnabled(offItem, keyframeOnly)).toBe(true)
  })
})

describe('toggleTimeRemap session contract', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useTimelineSettingsStore.getState().setFps(60)
    useProjectStore.getState().setCurrentProject({
      id: 'proj-time-remap',
      name: 'Time Remap',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 60 },
    })
  })

  it('dispatches setTimeRemap at frame so Rust computes natural time with composition fps when sourceFps differs', async () => {
    // Parent timeline is 60 fps, nested composition is 24 fps (240 frames), item has sourceFps = 48 and sourceStart = 12.
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-1',
        name: 'Sub',
        fps: 24,
        width: 1920,
        height: 1080,
        durationInFrames: 240,
        tracks: [],
        items: [],
        transitions: [],
        keyframes: [],
      },
    ])
    useItemsStore.getState().setItems([compItem({ sourceStart: 12, sourceFps: 48, speed: 1 })])
    useKeyframesStore.getState().setKeyframes([])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: EditorCommand[] = []
    const original = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, base, media) => {
      sent.push(typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command)
      return original(command, base, media)
    })

    toggleTimeRemap('c1', true, 160)
    await useSessionStore.getState().flush()

    expect(sent).toEqual([
      { op: 'setTimeRemap', composition_id: null, item_id: 'c1', enabled: true, frame: 160 },
    ])
    // 60 parent frames at 60 fps => 48 frames at sourceFps 48; + sourceStart 12 = nested frame 60.
    // Nested frame 60 at composition.fps = 24 is 2.5s (NOT 60 / 48 = 1.25s).
    const projected = useItemsStore.getState().itemById.c1 as CompositionItem
    expect(projected.timeRemap).toBeCloseTo(2.5, 9)

    toggleTimeRemap('c1', false, 160)
    await useSessionStore.getState().flush()

    expect(sent[1]).toEqual({ op: 'setTimeRemap', composition_id: null, item_id: 'c1', enabled: false })
    expect((useItemsStore.getState().itemById.c1 as CompositionItem).timeRemap).toBeUndefined()
  })
})
