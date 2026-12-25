import { beforeEach, describe, expect, it, vi } from 'vitest'
import { isKeyboardEventInInteractiveWidget } from '@/config/hotkeys'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  FADER_MAX_DB,
  FADER_MIN_DB,
  resolveSliderKeyValue,
  shouldIgnoreSliderPointerDown,
} from '../model/mixer-model'
import { createMasterFaderDragController } from './master-strip'

describe('MasterStrip drag controller', () => {
  beforeEach(() => {
    usePlaybackStore.getState().setMasterBusDb(-6)
  })

  it('restores the pre-drag masterBusDb on pointercancel without committing', () => {
    const commitDb = vi.fn()
    const drag = createMasterFaderDragController({
      getCommittedDb: () => usePlaybackStore.getState().masterBusDb,
      setLiveDb: (db) => usePlaybackStore.getState().setMasterBusDb(db),
      commitDb,
    })

    drag.start(-18)
    expect(usePlaybackStore.getState().masterBusDb).toBe(-18)

    drag.move(-30)
    expect(usePlaybackStore.getState().masterBusDb).toBe(-30)

    drag.cancel()
    expect(usePlaybackStore.getState().masterBusDb).toBe(-6)
    expect(commitDb).not.toHaveBeenCalled()
    expect(drag.isDragging()).toBe(false)
  })

  it('commits the final dragged dB once on pointerup', () => {
    const commitDb = vi.fn()
    const drag = createMasterFaderDragController({
      getCommittedDb: () => usePlaybackStore.getState().masterBusDb,
      setLiveDb: (db) => usePlaybackStore.getState().setMasterBusDb(db),
      commitDb,
    })

    drag.start(-12)
    drag.move(-15.5)
    drag.finish()

    expect(commitDb).toHaveBeenCalledTimes(1)
    expect(commitDb).toHaveBeenCalledWith(-15.5)
    expect(drag.isDragging()).toBe(false)
  })

  it('ignores non-primary clicks and second double-click press on mixer sliders', () => {
    const lastPress = { current: { at: -Infinity, x: 0, y: 0 } }
    // Right-click (button 2) must be ignored and must not taint double-click tracking.
    expect(
      shouldIgnoreSliderPointerDown({ button: 2, timeStamp: 100, clientX: 50, clientY: 50 }, lastPress),
    ).toBe(true)
    // First primary press starts a normal drag.
    expect(
      shouldIgnoreSliderPointerDown({ button: 0, timeStamp: 200, clientX: 50, clientY: 50 }, lastPress),
    ).toBe(false)
    // Second primary press within 400ms & 4px is ignored so onDoubleClick resets cleanly.
    expect(
      shouldIgnoreSliderPointerDown({ button: 0, timeStamp: 350, clientX: 52, clientY: 51 }, lastPress),
    ).toBe(true)
    // A later press starts a fresh drag.
    expect(
      shouldIgnoreSliderPointerDown({ button: 0, timeStamp: 900, clientX: 50, clientY: 50 }, lastPress),
    ).toBe(false)
  })

  it('resolves slider keyboard adjustments and protects focused sliders from global hotkeys', () => {
    const opts = { min: FADER_MIN_DB, max: FADER_MAX_DB, step: 0.5, shiftMultiplier: 5, resetValue: 0 }
    expect(resolveSliderKeyValue({ key: 'ArrowUp', shiftKey: false }, -6, opts)).toBe(-5.5)
    expect(resolveSliderKeyValue({ key: 'ArrowUp', shiftKey: true }, -6, opts)).toBe(-3.5)
    expect(resolveSliderKeyValue({ key: 'Home', shiftKey: false }, -6, opts)).toBe(FADER_MIN_DB)
    expect(resolveSliderKeyValue({ key: 'End', shiftKey: false }, -6, opts)).toBe(FADER_MAX_DB)
    expect(resolveSliderKeyValue({ key: 'Backspace', shiftKey: false }, -6, opts)).toBe(0)
    expect(resolveSliderKeyValue({ key: '0', shiftKey: false }, -6, opts)).toBe(0)

    const fakeElement = Object.create(
      typeof Element !== 'undefined' ? Element.prototype : Object.prototype,
    ) as Element
    fakeElement.closest = ((selector: string) =>
      selector === '[role="slider"]' ? fakeElement : null) as Element['closest']
    const prevElement = (globalThis as { Element?: unknown }).Element
    if (typeof Element === 'undefined') {
      ;(globalThis as { Element?: unknown }).Element = Object.getPrototypeOf(fakeElement).constructor
    }
    try {
      for (const key of ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', '0', 'Backspace']) {
        expect(
          isKeyboardEventInInteractiveWidget({
            key,
            ctrlKey: false,
            metaKey: false,
            target: fakeElement,
          } as unknown as KeyboardEvent),
        ).toBe(true)
      }
      // Ctrl/Meta shortcuts still reach global handlers.
      expect(
        isKeyboardEventInInteractiveWidget({
          key: 'Backspace',
          ctrlKey: true,
          metaKey: false,
          target: fakeElement,
        } as unknown as KeyboardEvent),
      ).toBe(false)
      // Unrelated keys (like Space) are not swallowed by the slider guard.
      expect(
        isKeyboardEventInInteractiveWidget({
          key: ' ',
          ctrlKey: false,
          metaKey: false,
          target: fakeElement,
        } as unknown as KeyboardEvent),
      ).toBe(false)
    } finally {
      if (prevElement === undefined) {
        delete (globalThis as { Element?: unknown }).Element
      }
    }
  })
})
