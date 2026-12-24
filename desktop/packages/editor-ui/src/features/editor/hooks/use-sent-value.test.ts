import { afterEach, describe, expect, it, vi } from 'vitest'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import { showUntilStored, type SentValue } from './use-sent-value'

function holder() {
  let shown: SentValue<number> | null = null
  return {
    get shown() {
      return shown?.value ?? null
    },
    set: (next: SentValue<number> | null | ((now: SentValue<number> | null) => SentValue<number> | null)) => {
      shown = typeof next === 'function' ? next(shown) : next
    },
  }
}

describe('showUntilStored', () => {
  afterEach(() => vi.restoreAllMocks())

  it('keeps the value until the whole queue is stored, not only its own command', async () => {
    let finish = () => {}
    vi.spyOn(useSessionStore.getState(), 'flush').mockReturnValue(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    const state = holder()
    const done = showUntilStored({ scope: 'clip', value: 1 }, state.set, async () => ({ revision: 7 }))
    await Promise.resolve()
    await Promise.resolve()
    expect(state.shown).toBe(1)
    finish()
    await done
    expect(state.shown).toBeNull()
  })

  it('gives a refused value up at once, and leaves a newer one alone', async () => {
    const flush = vi.spyOn(useSessionStore.getState(), 'flush')
    const state = holder()
    const refuse = () => Promise.reject(new Error('refused'))
    await showUntilStored({ scope: 'clip', value: 1 }, state.set, refuse)
    expect(state.shown).toBeNull()
    expect(flush).not.toHaveBeenCalled()

    const older = showUntilStored({ scope: 'clip', value: 1 }, state.set, refuse)
    state.set({ scope: 'clip', value: 2 })
    await older
    expect(state.shown).toBe(2)
  })
})
