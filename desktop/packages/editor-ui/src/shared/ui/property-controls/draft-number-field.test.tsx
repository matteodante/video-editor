import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const harness = vi.hoisted(() => {
  const states: unknown[] = []
  const refs: Array<{ current: unknown }> = []
  const cleanups: Array<() => void> = []
  let stateIdx = 0
  let refIdx = 0
  return {
    reset() {
      states.length = 0
      refs.length = 0
      cleanups.length = 0
      stateIdx = 0
      refIdx = 0
    },
    beginRender() {
      stateIdx = 0
      refIdx = 0
    },
    useState<T>(init: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] {
      const i = stateIdx++
      if (!(i in states)) states[i] = typeof init === 'function' ? (init as () => T)() : init
      return [
        states[i] as T,
        (next: T | ((prev: T) => T)) => {
          states[i] = typeof next === 'function' ? (next as (prev: T) => T)(states[i] as T) : next
        },
      ]
    },
    useRef<T>(init: T): { current: T } {
      const i = refIdx++
      if (!(i in refs)) refs[i] = { current: init }
      return refs[i] as { current: T }
    },
    useEffect(fn: () => void | (() => void)) {
      const cleanup = fn()
      if (typeof cleanup === 'function') cleanups.push(cleanup)
    },
    useCallback<T>(fn: T): T {
      return fn
    },
    unmount() {
      while (cleanups.length > 0) cleanups.pop()?.()
    },
  }
})

vi.mock('react', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react')>()
  return {
    ...actual,
    useState: harness.useState,
    useRef: harness.useRef,
    useEffect: harness.useEffect,
    useCallback: harness.useCallback,
  }
})

import { cancelActivePropertyDrag, usePropertyDrag } from './use-property-drag'
import { DraftNumberField } from './draft-number-field'

describe('DraftNumberField Escape cancel and Enter commit', () => {
  beforeEach(() => {
    harness.reset()
  })

  afterEach(() => {
    harness.unmount()
  })

  it('drops the typed draft on Escape without committing on the subsequent blur', () => {
    const onCommit = vi.fn()
    const render = (value = 1.5) => {
      harness.beginRender()
      return DraftNumberField({ value, onCommit, 'aria-label': 'Speed 1' })
    }

    let el = render(1.5)
    expect(el.props.value).toBe(1.5)

    // User types a new number into the input.
    ;(el.props.onChange as (ev: unknown) => void)({
      target: { value: '3.25' },
      nativeEvent: { inputType: 'insertText' },
    })
    el = render(1.5)
    expect(el.props.value).toBe('3.25')

    // User presses Escape -> prevents default, stops propagation, drops draft, triggers blur.
    const preventDefault = vi.fn()
    const stopPropagation = vi.fn()
    let blurred = false
    ;(el.props.onKeyDown as (ev: unknown) => void)({
      key: 'Escape',
      preventDefault,
      stopPropagation,
      currentTarget: {
        blur: () => {
          blurred = true
          ;(el.props.onBlur as () => void)()
        },
      },
    })

    expect(preventDefault).toHaveBeenCalledTimes(1)
    expect(stopPropagation).toHaveBeenCalledTimes(1)
    expect(blurred).toBe(true)
    expect(onCommit).not.toHaveBeenCalled()

    el = render(1.5)
    expect(el.props.value).toBe(1.5)
  })

  it('commits the typed draft once on Enter blur', () => {
    const onCommit = vi.fn()
    const render = (value = 1.5) => {
      harness.beginRender()
      return DraftNumberField({ value, onCommit, 'aria-label': 'Speed 1' })
    }

    let el = render(1.5)
    ;(el.props.onChange as (ev: unknown) => void)({
      target: { value: '2.75' },
      nativeEvent: { inputType: 'insertText' },
    })
    el = render(1.5)
    ;(el.props.onKeyDown as (ev: unknown) => void)({
      key: 'Enter',
      currentTarget: {
        blur: () => {
          ;(el.props.onBlur as () => void)()
        },
      },
    })

    expect(onCommit).toHaveBeenCalledTimes(1)
    expect(onCommit).toHaveBeenCalledWith(2.75)
  })
})

describe('numeric property gestures', () => {
  class Field extends EventTarget {
    captured: number | null = null
    getBoundingClientRect() { return { width: 100 } }
    setPointerCapture(id: number) { this.captured = id }
    hasPointerCapture(id: number) { return this.captured === id }
    releasePointerCapture() { this.captured = null }
  }

  beforeEach(() => {
    harness.reset()
    vi.stubGlobal('HTMLInputElement', Field)
    vi.stubGlobal('document', { activeElement: null })
    vi.stubGlobal('window', new EventTarget())
    vi.useFakeTimers()
  })
  afterEach(() => {
    harness.unmount()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  function press(live = true) {
    const field = new Field()
    const commit = vi.fn()
    const preview = vi.fn()
    const click = vi.fn()
    const drag = usePropertyDrag({
      value: 10, step: 1, min: 0, max: 100, onLiveChange: live ? preview : undefined, onCommit: commit, onClick: click,
    })
    drag.onPointerDown({
      button: 0, pointerId: 1, clientX: 0, isPrimary: true,
      currentTarget: field, target: field, preventDefault() {},
    } as unknown as Parameters<typeof drag.onPointerDown>[0])
    const send = (type: string, clientX: number, attrs = {}) =>
      field.dispatchEvent(Object.assign(new Event(type), { clientX, pointerId: 1, ...attrs }))
    return { field, commit, click, preview, send }
  }

  it('keeps click jitter editable and never stores a rounded value', () => {
    const { click, send, commit } = press()
    send('pointermove', 2)
    send('pointerup', 2)
    expect(click).toHaveBeenCalledOnce()
    expect(commit).not.toHaveBeenCalled()
  })

  it('releases the previous tab before keyboard shortcuts can affect it during a drag', () => {
    const tab = { blur: vi.fn() }
    vi.stubGlobal('HTMLElement', Object)
    vi.stubGlobal('document', { activeElement: tab })
    const { send } = press()
    expect(tab.blur).toHaveBeenCalledOnce()
    send('pointerup', 10)
  })

  it('previews the last move in a burst while held, switches precision without jumping and commits once', () => {
    const { preview, send, commit } = press()
    send('pointermove', 5)
    send('pointermove', 15, { altKey: true })
    send('pointermove', 18, { shiftKey: true })
    expect(preview.mock.calls).toEqual([[15]])
    vi.advanceTimersByTime(16)
    expect(preview.mock.calls).toEqual([[15], [46]])
    expect(commit).not.toHaveBeenCalled()
    send('pointerup', 18)
    expect(commit.mock.calls).toEqual([[46]])
  })

  it('keeps sibling edits made when pressing a second field', () => {
    const { send, commit } = press(false)
    send('pointermove', 8)
    harness.beginRender()
    const current = vi.fn()
    usePropertyDrag({ value: 10, step: 1, min: 0, max: 100, onCommit: current, onClick: vi.fn() })
    send('pointerup', 8)
    expect(commit).not.toHaveBeenCalled()
    expect(current).toHaveBeenCalledExactlyOnceWith(18)
  })

  it('uses the same baseline to preview and commit even after the inspector reflects its own live value', () => {
    const { send, commit } = press()
    send('pointermove', 8)
    harness.beginRender()
    const rewritten = vi.fn()
    usePropertyDrag({ value: 18, step: 1, onCommit: rewritten, onLiveChange: vi.fn(), onClick: vi.fn() })
    send('pointerup', 8)
    expect(commit).toHaveBeenCalledExactlyOnceWith(18)
    expect(rewritten).not.toHaveBeenCalled()
  })

  it.each(['pointercancel', 'lostpointercapture', 'blur', 'Escape', 'seek', 'unmount'])(
    'drops pending edits on %s and ignores a late release',
    (reason) => {
      const { preview, send, commit, field } = press()
      send('pointermove', 60, { pointerId: 2 })
      send('pointermove', 5)
      send('pointermove', 10)
      if (reason === 'Escape') window.dispatchEvent(Object.assign(new Event('keydown'), { key: 'Escape' }))
      else if (reason === 'blur') window.dispatchEvent(new Event('blur'))
      else if (reason === 'seek') cancelActivePropertyDrag()
      else if (reason === 'unmount') harness.unmount()
      else send(reason, 10)
      send('pointerup', 20)
      vi.runAllTimers()
      expect(preview.mock.calls).toEqual([[15], [10]])
      expect(field.captured).toBeNull()
      expect(commit).not.toHaveBeenCalled()
    },
  )
})
