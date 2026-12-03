export interface RafCoalescedCallback<T> {
  queue: (value: T) => void
  flush: () => void
  cancel: () => void
}

export function createRafCoalescedCallback<T>(
  callback: (value: T) => void,
): RafCoalescedCallback<T> {
  let pending: T | null = null
  let rafId: number | null = null

  const run = () => {
    rafId = null
    const value = pending
    pending = null
    if (value !== null) callback(value)
  }

  const cancel = () => {
    pending = null
    if (rafId !== null) {
      cancelAnimationFrame(rafId)
      rafId = null
    }
  }

  return {
    queue(value) {
      pending = value
      if (rafId === null) rafId = requestAnimationFrame(run)
    },
    flush() {
      if (rafId !== null) cancelAnimationFrame(rafId)
      run()
    },
    cancel,
  }
}
