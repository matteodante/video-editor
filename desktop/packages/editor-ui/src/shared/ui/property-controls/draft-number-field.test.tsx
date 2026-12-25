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
