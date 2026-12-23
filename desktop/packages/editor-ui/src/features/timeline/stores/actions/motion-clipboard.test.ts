import { beforeEach, describe, expect, it, vi } from 'vitest'
import React, { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { toast } from 'sonner'
import { HOTKEYS } from '@/config/hotkeys'
import type { TFunction } from 'i18next'
import { createMotionLayerClipboardCommands } from '@/features/editor/components/compose-workspace/motion-layer-clipboard'
import { useClipboardStore } from '@/shared/state/clipboard'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import type { ItemKeyframes } from '@/types/keyframe'
import { useClipboardShortcuts } from '../../hooks/shortcuts/use-clipboard-shortcuts'
import { useKeyframeDragCommands } from '../../components/use-keyframe-drag-commands'
import { buildKeyframePastePlan } from '../../components/keyframe-graph-panel-model'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
  setTimelineState,
} from '../../test-helpers'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useKeyframeSelectionStore } from '../keyframe-selection-store'
import { useSessionStore } from '../session-store'

vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn(), warning: vi.fn() } }))

const shortcuts = new Map<string, (event: Pick<KeyboardEvent, 'preventDefault'>) => void>()
vi.mock('react-hotkeys-hook', async (importOriginal) => ({
  ...await importOriginal<typeof import('react-hotkeys-hook')>(),
  useHotkeys: (key: string, handler: () => void, options: { enabled?: boolean }) => {
    if (options.enabled !== false) shortcuts.set(key, handler)
  },
}))

function press(key: string) {
  function Hook() {
    useClipboardShortcuts()
    return null
  }
  shortcuts.clear()
  // Read current selections in the server-rendered hook, as a mounted editor would.
  const liveSnapshot = vi.spyOn(React, 'useSyncExternalStore')
    .mockImplementation((_subscribe, getSnapshot) => getSnapshot())
  try {
    renderToStaticMarkup(createElement(Hook))
  } finally {
    liveSnapshot.mockRestore()
  }
  shortcuts.get(key)!({ preventDefault: vi.fn() })
}

function layerMenu(selectItems = vi.fn()) {
  const { items, tracks } = useItemsStore.getState()
  return createMotionLayerClipboardCommands({
    items, tracks, trackById: new Map(tracks.map((t) => [t.id, t])),
    compositionById: {}, activeCompositionId: null, layerRowHeight: 32,
    selectItems, expandLayerItemIds: (ids) => ids,
  })
}

function pasteKeys(relativeFrame: number) {
  let paste!: () => void
  function Hook() {
    const selection = useKeyframeSelectionStore.getState()
    const allItemsById = useItemsStore.getState().itemById
    const allKeyframesByItemId = useKeyframesStore.getState().keyframesByItemId
    paste = useKeyframeDragCommands({
      selectedItemForEditor: allItemsById.first!,
      selectedItemKeyframes: allKeyframesByItemId.first ?? null,
      selectedEditorKeyframes: [],
      keyframesByProperty: {},
      allAvailableProperties: ['opacity', 'x', 'y'],
      transitionBlockedRanges: [],
      vectorBaseTransform: {
        x: 0, y: 0, width: 120, height: 80, anchorX: 0, anchorY: 0,
        rotation: 0, opacity: 1, cornerRadius: 0,
      },
      relativeFrame,
      canvas: { width: 1920, height: 1080, fps: 30 },
      allItemsById,
      allKeyframesByItemId,
      keyframeClipboard: selection.clipboard,
      t: ((key: string) => key) as TFunction,
      _updateKeyframe: vi.fn(),
      ensureVectorKeyframeForLiveEdit: () => null,
      applyVectorKeyframeUpdates: () => false,
      selectKeyframe: selection.selectKeyframe,
      selectKeyframes: selection.selectKeyframes,
      clearKeyframeSelection: selection.clearSelection,
      copySelectedKeyframes: selection.copySelectedKeyframes,
      cutSelectedKeyframes: selection.cutSelectedKeyframes,
      clearKeyframeClipboard: selection.clearClipboard,
      setSelectedProperty: vi.fn(),
      promotedVectorDragIdsRef: { current: new Map() },
      valueScrubCreatedKeyframesRef: { current: new Map() },
    }).handlePasteKeyframes
    return null
  }
  renderToStaticMarkup(createElement(Hook))
  paste()
}

function animation(): ItemKeyframes {
  return {
    itemId: 'animated',
    properties: [{
      property: 'opacity',
      keyframes: [
        { id: 'zero', frame: 0, value: 0, easing: 'linear' },
        { id: 'one', frame: 28, value: 1, easing: 'linear' },
      ],
    }],
    vectorProperties: [{
      property: 'position',
      keyframes: [
        {
          id: 'path', frame: 9, value: { x: 21, y: -3 }, easing: 'linear',
          spatial: { inTangent: { x: -8, y: 1 }, outTangent: { x: 8, y: -1 } },
          temporalEase: { out: { speed: 0, influence: 72 } },
        },
        { id: 'end', frame: 19, value: { x: 38, y: 7 }, easing: 'linear' },
      ],
    }],
    controls: [{ kind: 'layer', id: 'source', name: 'Source', value: 'parent' }],
    propertyLinks: [{
      type: 'link', sourceItemId: 'parent', sourceProperty: 'rotation',
      targetProperty: 'rotation', enabled: true, timeOffsetFrames: 0,
    }],
  }
}

describe('Motion and timeline clipboard', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    resetTimelineCompositionTestState()
    useClipboardStore.getState().clearItemsClipboard()
    useKeyframeSelectionStore.getState().clearSelection()
    useKeyframeSelectionStore.getState().clearClipboard()
    useSelectionStore.getState().clearItemSelection()
    useEditorStore.setState({ linkedSelectionEnabled: true })
    usePlaybackStore.setState({ currentFrame: 150 })
    const ref = { x: 0, y: 0, width: 120, height: 80, rotation: 0 }
    setTimelineState({
      tracks: [
        makeTimelineTrack({ id: 'track-v1', name: 'V1', order: 0, kind: 'video' }),
        makeTimelineTrack({ id: 'track-v2', name: 'V2', order: 1, kind: 'video' }),
      ],
      items: [
        makeTimelineVideoItem({ id: 'first' }),
        makeTimelineVideoItem({
          id: 'animated', from: 60,
          transformParent: {
            parentItemId: 'parent', parentReference: ref,
            childLocalReference: ref, childWorldReference: ref,
          },
          trackMatte: { layerId: 'parent', mode: 'alpha' },
        }),
        makeTimelineVideoItem({ id: 'parent', from: 60, trackId: 'track-v2' }),
      ],
      keyframes: [animation()],
    })
    installTestSessionBridge()
    vi.clearAllMocks()
  })

  it('pastes both scalar axes without losing scale units or merging unrelated collisions', () => {
    const options: Parameters<typeof buildKeyframePastePlan>[0] = {
      clipboard: {
        originFrame: 0, sourceRefs: [],
        keyframes: [
          { property: 'y', frame: 0, value: -3, vector: { value: { x: 21, y: -3 } }, easing: 'linear' },
          { property: 'x', frame: 0, value: 12, easing: 'linear' },
          { property: 'width', frame: 1, value: 50, vector: { value: { x: 50, y: 125 } }, easing: 'ease-in' },
          { property: 'opacity', frame: 2, value: 1, easing: 'linear' },
        ],
      },
      item: useItemsStore.getState().itemById.first!, anchorFrame: 1,
      itemKeyframes: { itemId: 'first', properties: [], separatedVectorProperties: ['position', 'scale'] },
      availableProperties: ['x', 'y', 'width', 'height', 'opacity'],
      blockedRanges: [{
        start: 3, end: 4, role: 'incoming',
        transition: {
          id: 'transition', type: 'crossfade', presentation: 'fade', timing: 'linear',
          leftClipId: 'other', rightClipId: 'first', trackId: 'track-v1', durationInFrames: 2,
        },
      }],
      supportsVectors: true, baseTransform: { width: 120, height: 80 },
    }
    const plan = buildKeyframePastePlan(options)
    expect(plan.scalarPayloads.map((key) => [key.property, key.value, key.frame])).toEqual([
      ['x', 21, 1], ['y', -3, 1], ['width', 60, 2], ['height', 100, 2],
    ])
    expect(plan).toMatchObject({ skippedUnsupported: 0, skippedBlocked: 1, skippedCollision: 1 })
    const partial = buildKeyframePastePlan({ ...options, availableProperties: ['x'] })
    expect(partial.scalarPayloads.map((key) => key.value)).toEqual([12])
  })

  it('keeps separated Position lanes independent through paste and undo', async () => {
    const { items, tracks } = useItemsStore.getState()
    setTimelineState({
      items, tracks,
      keyframes: [
        animation(),
        {
          itemId: 'first', separatedVectorProperties: ['position'],
          properties: [{
            property: 'x', keyframes: [{ id: 'existing', frame: 0, value: 4, easing: 'linear' }],
          }],
        },
      ],
    })
    installTestSessionBridge()
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForProperty('animated', 'y')
    selection.copySelectedKeyframes()
    pasteKeys(3)
    await useSessionStore.getState().flush()
    const target = () => useKeyframesStore.getState().keyframesByItemId.first
    expect(target()?.properties.map((lane) => [lane.property, lane.keyframes.map(k => [k.frame, k.value])]))
      .toEqual([['x', [[0, 4], [3, 21], [13, 38]]], ['y', [[3, -3], [13, 7]]]])
    expect(target()?.vectorProperties ?? []).toHaveLength(0)
    await useSessionStore.getState().undo()
    expect(target()?.properties[0]?.keyframes.map(k => k.value)).toEqual([4])
  })

  it('does not publish a refused keyframe cut or run an immediate paste from it', async () => {
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForItem('animated')
    const selected = useKeyframeSelectionStore.getState().selectedKeyframes
    vi.spyOn(window.editorHost!.session!, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: cut refused ({"error":"invalid"})'),
    )
    selection.cutSelectedKeyframes()
    pasteKeys(1)
    await useSessionStore.getState().flush()
    expect(useKeyframeSelectionStore.getState().clipboard).toBeNull()
    expect(useKeyframeSelectionStore.getState().selectedKeyframes).toEqual(selected)
    expect(useKeyframeSelectionStore.getState().isCut).toBe(false)
    expect(useKeyframesStore.getState().keyframesByItemId.first).toBeUndefined()
    expect(toast.success).not.toHaveBeenCalled()
  })

  it('allows one immediate paste from an accepted keyframe cut', async () => {
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForItem('animated')
    selection.cutSelectedKeyframes()
    pasteKeys(1)
    pasteKeys(2)
    await useSessionStore.getState().flush()
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().keyframesByItemId.first?.properties[0]?.keyframes.map(k => k.frame))
      .toEqual([1, 29])
    expect(toast.success).toHaveBeenCalledTimes(1)
    expect(useKeyframeSelectionStore.getState().clipboard).toBeNull()
  })

  it('does not paste, change the clipboard, or show success when Rust rejects a cut', async () => {
    useSelectionStore.getState().selectItems(['parent'])
    press(HOTKEYS.COPY)
    const before = useClipboardStore.getState().itemsClipboard
    vi.clearAllMocks()
    useSelectionStore.getState().selectItems(['first'])
    vi.spyOn(window.editorHost!.session!, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: cut refused ({"error":"invalid"})'),
    )
    press(HOTKEYS.CUT)
    press(HOTKEYS.PASTE)
    await useSessionStore.getState().flush()
    expect(useClipboardStore.getState().itemsClipboard).toBe(before)
    expect(useSelectionStore.getState().selectedItemIds).toEqual(['first'])
    expect(useItemsStore.getState().items).toHaveLength(3)
    expect(toast.success).not.toHaveBeenCalled()
  })

  it('does not select phantom Motion layers or announce a refused paste', async () => {
    const selectItems = vi.fn()
    const menu = layerMenu(selectItems)
    menu.copy(['animated'])
    vi.clearAllMocks()
    vi.spyOn(window.editorHost!.session!, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: paste refused ({"error":"invalid"})'),
    )
    menu.paste()
    await useSessionStore.getState().flush()
    expect(selectItems).not.toHaveBeenCalled()
    expect(toast.success).not.toHaveBeenCalled()
    expect(useItemsStore.getState().items).toHaveLength(3)
  })

  it('accepts a single immediate paste from a cut while the bridge is pending', async () => {
    useSelectionStore.getState().selectItems(['first'])
    press(HOTKEYS.CUT)
    press(HOTKEYS.PASTE)
    press(HOTKEYS.PASTE)
    await useSessionStore.getState().flush()
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().items).toHaveLength(3)
    expect(useItemsStore.getState().items.filter(item => item.from === 150)).toHaveLength(1)
    expect(useClipboardStore.getState().itemsClipboard).toBeNull()
  })

  it('creates a fallback video track above audio', async () => {
    useSelectionStore.getState().selectItems(['first'])
    press(HOTKEYS.COPY)
    setTimelineState({
      tracks: [makeTimelineTrack({ id: 'a', name: 'A1', order: 0, kind: 'audio' })], items: [],
    })
    installTestSessionBridge()
    press(HOTKEYS.PASTE)
    await useSessionStore.getState().flush()
    const tracks = useItemsStore.getState().tracks.toSorted((a, b) => a.order - b.order)
    expect(tracks.map(track => track.kind)).toEqual(['video', 'audio'])
  })

  it('pastes every Position diamond, both axes and curve handles into an empty lane in one undo', async () => {
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForItem('animated')
    selection.copySelectedKeyframes()
    pasteKeys(3)
    await useSessionStore.getState().flush()
    const lane = () => useKeyframesStore.getState().getVectorKeyframesForProperty('first', 'position')
    expect(lane().map((key) => [key.frame, key.value.x, key.value.y]))
      .toEqual([[12, 21, -3], [22, 38, 7]])
    expect(lane()[0]?.spatial).toEqual(animation().vectorProperties![0]!.keyframes[0]!.spatial)
    expect(lane()[0]?.temporalEase?.out?.influence).toBe(72)
    expect(useKeyframesStore.getState().keyframesByItemId.first?.properties[0]?.keyframes).toHaveLength(2)
    await useSessionStore.getState().undo()
    expect(useKeyframesStore.getState().keyframesByItemId.first).toBeUndefined()
    await useSessionStore.getState().redo()
    expect(lane()).toHaveLength(2)
  })

  it('uses the latest clipboard without pasting both layers and keyframes', () => {
    const keys = useKeyframeSelectionStore.getState()
    layerMenu().copy(['animated'])
    keys.selectAllForItem('animated')
    keys.copySelectedKeyframes()
    expect(useClipboardStore.getState().itemsClipboard).toBeNull()
    keys.clearSelection()
    useSelectionStore.getState().selectItems(['first'])
    press(HOTKEYS.COPY)
    expect(useKeyframeSelectionStore.getState().clipboard).toBeNull()
  })

  it('rejects a cut paste beyond the clip end without collapsing keys onto its last frame', async () => {
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForItem('animated')
    selection.cutSelectedKeyframes()
    await useSessionStore.getState().flush()
    pasteKeys(58)
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().keyframesByItemId.first).toBeUndefined()
    expect(useKeyframeSelectionStore.getState().isCut).toBe(true)
    await useSessionStore.getState().undo()
    const restored = useKeyframesStore.getState().keyframesByItemId.animated
    expect(restored?.vectorProperties?.[0]?.keyframes).toHaveLength(2)
    expect(restored?.properties[0]?.keyframes).toHaveLength(2)
  })

  it('cutting only the secondary handles moves whole Position keys and retains them on a refusal', async () => {
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForProperty('animated', 'y')
    selection.cutSelectedKeyframes()
    await useSessionStore.getState().flush()
    vi.spyOn(window.editorHost!.session!, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: paste refused ({"error":"invalid"})'),
    )
    pasteKeys(1)
    await useSessionStore.getState().flush()
    expect(useKeyframeSelectionStore.getState().isCut).toBe(true)
    expect(useKeyframeSelectionStore.getState().selectedKeyframes).toHaveLength(0)
    expect(toast.success).not.toHaveBeenCalled()
    pasteKeys(1)
    await useSessionStore.getState().flush()
    expect(useKeyframesStore.getState().getVectorKeyframesForProperty('first', 'position')
      .map((key) => [key.frame, key.value.x, key.value.y])).toEqual([[1, 21, -3], [11, 38, 7]])
    expect(useKeyframeSelectionStore.getState().isCut).toBe(false)
  })

  it('moves animation and linked audio together on cut and paste, including an occupied video track', async () => {
    setTimelineState({
      tracks: [
        makeTimelineTrack({ id: 'track-v1', name: 'V1', order: 0, kind: 'video' }),
        makeTimelineTrack({ id: 'track-a1', name: 'A1', order: 1, kind: 'audio' }),
      ],
      items: [
        makeTimelineVideoItem({ id: 'animated', linkedGroupId: 'pair' }),
        makeTimelineAudioItem({ id: 'sound', linkedGroupId: 'pair' }),
        makeTimelineVideoItem({ id: 'obstacle', from: 150 }),
      ],
      keyframes: [{ itemId: 'animated', properties: animation().properties }],
    })
    installTestSessionBridge()
    useSelectionStore.getState().selectItems(['animated'])
    press(HOTKEYS.CUT)
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().items.map((item) => item.id)).toEqual(['obstacle'])
    press(HOTKEYS.PASTE)
    await useSessionStore.getState().flush()
    const pasted = useItemsStore.getState().items.filter((item) => item.id !== 'obstacle')
    // The playhead is where it lands: the occupied track is passed over for a new one.
    expect(pasted.map((item) => item.from)).toEqual([150, 150])
    expect(pasted.map((item) => item.trackId)).not.toContain('track-v1')
    expect(pasted[0]?.linkedGroupId).toBe(pasted[1]?.linkedGroupId)
    const video = pasted.find((item) => item.type === 'video')!
    expect(useKeyframesStore.getState().keyframesByItemId[video.id]?.properties[0]?.keyframes)
      .toHaveLength(2)
    expect(useClipboardStore.getState().itemsClipboard).toBeNull()
  })

  it('maintains timing between animated layers when only one destination track is occupied', async () => {
    useSelectionStore.getState().selectItems(['animated', 'parent'])
    press(HOTKEYS.COPY)
    usePlaybackStore.setState({ currentFrame: 0 })
    press(HOTKEYS.PASTE)
    await useSessionStore.getState().flush()
    const pasted = useItemsStore.getState().items.filter((item) =>
      useSelectionStore.getState().selectedItemIds.includes(item.id))
    expect(pasted.map((item) => item.from)).toEqual([0, 0])
    expect(new Set(pasted.map((item) => item.trackId)).size).toBe(2)
    expect(pasted[0]?.transformParent?.parentItemId).toBe(pasted[1]?.id)
  })

  it('keeps cut content for retry on a refused paste', async () => {
    useSelectionStore.getState().selectItems(['animated'])
    press(HOTKEYS.CUT)
    await useSessionStore.getState().flush()
    const cut = useClipboardStore.getState().itemsClipboard
    expect(cut?.copyType).toBe('cut')
    vi.spyOn(window.editorHost!.session!, 'applyCommand').mockRejectedValueOnce(
      new Error('EngineRefusalError: paste refused ({"error":"invalid"})'),
    )
    press(HOTKEYS.PASTE)
    await useSessionStore.getState().flush()
    expect(useClipboardStore.getState().itemsClipboard).toBe(cut)
  })

  it('deletes only the chosen layer on a shared track, keeping the other clip animated', async () => {
    layerMenu().delete(['first'], ['track-v1'])
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().items.map((item) => item.id)).toEqual(['animated', 'parent'])
    expect(useKeyframesStore.getState().keyframesByItemId.animated?.properties).toHaveLength(1)
    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().items).toHaveLength(3)
  })

  it('restores a removed layer and its dedicated track in one undo', async () => {
    layerMenu().delete(['parent'], ['track-v2'])
    await useSessionStore.getState().flush()
    expect(useItemsStore.getState().tracks.map((t) => t.id)).toEqual(['track-v1'])
    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().tracks).toHaveLength(2)
    expect(useItemsStore.getState().itemById.parent).toBeDefined()
  })

  it('pastes an independent animation from copy time, remaps layer references and survives redo', async () => {
    layerMenu().copy(['animated', 'parent'])
    layerMenu().delete(['animated'], ['track-v1'])
    await useSessionStore.getState().flush()
    layerMenu().paste()
    await useSessionStore.getState().flush()
    const pasted = useItemsStore.getState().items.filter((item) => item.from === 150)
    expect(pasted).toHaveLength(2)
    const [child, parent] = pasted
    const copiedKeys = () => useKeyframesStore.getState().keyframesByItemId[child!.id]
    expect(copiedKeys()?.properties[0]?.keyframes.map((k) => [k.frame, k.value]))
      .toEqual([[0, 0], [28, 1]])
    expect(copiedKeys()?.properties[0]?.keyframes[0]?.id).not.toBe('zero')
    expect(copiedKeys()?.vectorProperties?.[0]?.keyframes[0]?.spatial)
      .toEqual(animation().vectorProperties![0]!.keyframes[0]!.spatial)
    expect(copiedKeys()?.controls?.[0]?.value).toBe(parent!.id)
    expect(copiedKeys()?.propertyLinks?.[0]?.sourceItemId).toBe(parent!.id)
    expect(child?.transformParent?.parentItemId).toBe(parent!.id)
    expect(child).toMatchObject({ trackMatte: { layerId: parent!.id, mode: 'alpha' } })
    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().itemById[child!.id]).toBeUndefined()
    expect(copiedKeys()).toBeUndefined()
    await useSessionStore.getState().redo()
    expect(copiedKeys()?.vectorProperties?.[0]?.keyframes[0]?.value).toEqual({ x: 21, y: -3 })
    expect(copiedKeys()?.propertyLinks?.[0]?.sourceItemId).toBe(parent!.id)
  })
})
