import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { attachWindowMotionPathPointerInteraction } from '@/features/preview/utils/motion-path-pointer-interaction'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { projectSessionJsonToStores } from '@/features/timeline/stores/session-projection'
import { tryProjectDeltaPatchToStores } from '@/features/timeline/stores/session-store-helpers'
import { useSessionStore, type SessionTransactionHandle } from '@/features/timeline/stores/session-store'
import { useKeyframeDrag } from './use-keyframe-drag'
import { useTimingStripDrag } from './use-timing-strip-drag'

// Mount the window listeners from a single server render, with no DOM shim.
const cleanups: (() => void)[] = []
vi.mock('react', async (original) => ({
  ...await original<typeof import('react')>(),
  useEffect(effect: () => void | (() => void)) {
    const cleanup = effect()
    if (cleanup) cleanups.push(cleanup)
  },
  useEffectEvent: (callback: unknown) => callback,
}))

function mount<T>(hook: () => T): T {
  let api!: T
  function Harness() {
    api = hook()
    return null
  }
  renderToStaticMarkup(<Harness />)
  return api
}

function unmount() {
  for (const cleanup of cleanups.splice(0)) cleanup()
}

beforeEach(() => {
  vi.stubGlobal('window', new EventTarget())
})
afterEach(() => {
  unmount()
  useSessionStore.getState().resetSession()
  vi.unstubAllGlobals()
})

function pointer(type: string, pointerId = 1) {
  window.dispatchEvent(Object.assign(new Event(type), {pointerId, clientX: 24}))
}
function escape() {
  const event = Object.assign(new Event('keydown', {cancelable: true}), {key: 'Escape'})
  window.dispatchEvent(event)
  return event.defaultPrevented
}
function captureTarget() {
  let captured: number | null = null
  return {
    setPointerCapture: (id: number) => { captured = id },
    hasPointerCapture: (id: number) => captured === id,
    releasePointerCapture: () => { captured = null },
  } as unknown as HTMLButtonElement
}

it('rolls back the timing slide once, ignores late release and keeps only the next preview', () => {
  let tx: SessionTransactionHandle | undefined
  const onDragCancel = vi.fn(() => tx?.rollback())
  const commit = vi.fn()
  const api = mount(() => useTimingStripDrag({
    disabled: false,
    onKeyframeMove: vi.fn(),
    onDragStart: () => { tx = useSessionStore.getState().openTransaction('timing-strip') },
    onDragCancel,
    onDragEnd: () => tx?.cancel(),
    buildSelectionFramePreview: (_, delta) => ({previewFrames: {a: 10 + delta}}),
    commitSelectionFramePreview: commit,
  }))
  api.handleTimingStripSlideStart(['a'])
  api.handleTimingStripSlideChange(7, ['a'])
  expect(useSessionStore.getState().transactionDepth).toBe(1)
  api.handleTimingStripSlideCancel()
  api.handleTimingStripSlideCancel()
  api.handleTimingStripSlideEnd(['a'])
  expect(useSessionStore.getState().transactionDepth).toBe(0)
  expect(onDragCancel).toHaveBeenCalledOnce()
  expect(commit).not.toHaveBeenCalled()
  api.handleTimingStripSlideStart(['a'])
  api.handleTimingStripSlideChange(2, ['a'])
  api.handleTimingStripSlideEnd(['a'])
  expect(commit).toHaveBeenCalledExactlyOnceWith(['a'], {a: 12})
  expect(useSessionStore.getState().transactionDepth).toBe(0)
})

function startDrag(duplicate = false) {
  const onDragCancel = vi.fn()
  const onDragStart = vi.fn()
  const onDragEnd = vi.fn()
  const commit = vi.fn()
  const preview = vi.fn()
  const delta = vi.fn(() => true)
  const target = captureTarget()
  const api = mount(() => useKeyframeDrag({
    disabled: false, totalFrames: 100, snapEnabled: false, snapFrame: frame => frame,
    isPropertyLocked: () => false, selectedKeyframeIds: new Set(['a']),
    rowKeyframesByProperty: new Map(), keyframeMetaByIdRef: {current: new Map()},
    dragStateRef: {current: null}, selectionAnchorByPropertyRef: {current: new Map()},
    scheduleDragPreviewFrames: preview,
    buildSelectionFramePreview: (_, frames) => ({
      movableSelectionIds: ['a'], appliedDeltaFrames: frames, previewFrames: {a: frames},
    }),
    commitSelectionFramePreview: commit, duplicateSelectionFramePreview: commit,
    getLiveDragPixelsPerFrame: () => 2, onKeyframeMove: commit, onDuplicateKeyframes: commit,
    onDragCancel, onDragStart, onDragEnd, onSelectionFrameDelta: delta,
  }))
  api.handleKeyframePointerDown('opacity', 'a', {
    currentTarget: target, pointerId: 1, clientX: 4, button: 0, altKey: duplicate,
    preventDefault: vi.fn(), stopPropagation: vi.fn(),
  } as unknown as React.PointerEvent<HTMLButtonElement>)
  return {target, onDragCancel, onDragStart, onDragEnd, commit, delta, preview}
}

it.each(['escape', 'lostpointercapture', 'pointercancel', 'blur', 'unmount'])(
  'cancels the external frame preview once on %s and ignores release',
  mode => {
    const drag = startDrag()
    pointer('pointermove')
    pointer('lostpointercapture', 2)
    expect(drag.onDragStart).toHaveBeenCalledOnce()
    expect(drag.onDragCancel).not.toHaveBeenCalled()
    if (mode === 'escape') expect(escape()).toBe(true)
    else if (mode === 'unmount') unmount()
    else pointer(mode)
    pointer('pointerup')
    expect(drag.target.hasPointerCapture(1)).toBe(false)
    expect(drag.delta.mock.calls).toEqual([[10, 'preview'], [10, 'cancel']])
    expect(drag.onDragCancel).toHaveBeenCalledOnce()
    expect(drag.onDragEnd).not.toHaveBeenCalled()
    expect(drag.commit).not.toHaveBeenCalled()
    expect(escape()).toBe(false)
  },
)

it('does not open a transaction when Escape precedes the drag threshold', () => {
  const drag = startDrag()
  expect(escape()).toBe(true)
  pointer('pointermove')
  pointer('pointerup')
  expect(drag.onDragStart).not.toHaveBeenCalled()
  expect(drag.onDragCancel).not.toHaveBeenCalled()
  expect(drag.onDragEnd).not.toHaveBeenCalled()
  expect(drag.delta).not.toHaveBeenCalled()
})

it('keeps the normal release when the browser subsequently drops capture', () => {
  const drag = startDrag()
  pointer('pointermove')
  pointer('pointerup')
  pointer('lostpointercapture')
  expect(drag.delta.mock.calls).toEqual([[10, 'preview'], [10, 'commit']])
  expect(drag.onDragEnd).toHaveBeenCalledOnce()
  expect(drag.onDragCancel).not.toHaveBeenCalled()
})

it('drops an Alt-drag preview without touching any transaction', () => {
  const drag = startDrag(true)
  pointer('pointermove')
  expect(drag.preview).toHaveBeenLastCalledWith({a: 10})
  escape()
  pointer('pointerup')
  expect(drag.preview).toHaveBeenLastCalledWith(null)
  expect(drag.onDragStart).not.toHaveBeenCalled()
  expect(drag.onDragCancel).not.toHaveBeenCalled()
  expect(drag.commit).not.toHaveBeenCalled()
})

it.each(['escape', 'pointercancel', 'lostpointercapture', 'blur', 'pointerup'])(
  'ends the motion path interaction exactly once on %s',
  mode => {
    const target = captureTarget()
    const onCancel = vi.fn()
    const onCommit = vi.fn()
    const onMove = vi.fn()
    attachWindowMotionPathPointerInteraction({target, pointerId: 1, onMove, onCancel, onCommit})
    pointer('lostpointercapture', 2)
    pointer('pointermove')
    if (mode === 'escape') expect(escape()).toBe(true)
    else pointer(mode)
    pointer('pointermove')
    pointer('pointerup')
    pointer('lostpointercapture')
    expect(target.hasPointerCapture(1)).toBe(false)
    expect(onMove).toHaveBeenCalledOnce()
    expect(onCommit).toHaveBeenCalledTimes(mode === 'pointerup' ? 1 : 0)
    expect(onCancel).toHaveBeenCalledTimes(mode === 'pointerup' ? 0 : 1)
    expect(escape()).toBe(false)
  },
)

it('keeps the previous accepted keyframe move when the next drag rolls back', () => {
  const item = {id: 'clip', type: 'shape', trackId: 'v', from: 0, durationInFrames: 60}
  const keys = (frame: number) => ({
    itemId: item.id,
    lanes: [{property: 'opacity', keyframes: [{id: 'fade', frame, value: 0.6, easing: 'linear'}]}],
  })
  const before = projectSessionJsonToStores(JSON.stringify({
    schemaVersion: '2.1', id: 'moving-keys', revision: 1,
    metadata: {width: 1280, height: 720, fps: 30, backgroundColor: '#000000'},
    timeline: {
      tracks: [{id: 'v', kind: 'video', order: 0, items: []}],
      items: [item], keyframes: [keys(15)], transitions: [], compositions: [],
    },
  }))
  useKeyframesStore.getState()._updateKeyframe('clip', 'opacity', 'fade', {frame: 23})
  const optimistic = useKeyframesStore.getState().keyframes
  const projected = tryProjectDeltaPatchToStores({
    revision: 2, command: 'setItemKeyframes', compositionId: null,
    changes: ['keyframes'], affectedItemIds: [item.id], affectedFrameRanges: [],
    patch: {
      kind: 'items', compositionId: null, expectedItemCount: 1,
      items: {clip: item}, keyframes: {clip: keys(23)},
    },
  }, null, before)
  expect(projected).not.toBeNull()
  expect(useKeyframesStore.getState().keyframes).toBe(optimistic)
  useSessionStore.setState({lastCommittedDoc: projected!.doc})
  useSessionStore.getState().openTransaction('timing-strip').rollback()
  expect(useKeyframesStore.getState().keyframesByItemId.clip?.properties[0]?.keyframes[0]?.frame).toBe(23)
})
