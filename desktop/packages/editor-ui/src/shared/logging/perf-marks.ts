const HAS_PERF =
  typeof performance !== 'undefined' &&
  typeof performance.mark === 'function' &&
  typeof performance.measure === 'function'

export function perfMarkRender(name: string): void {
  if (!HAS_PERF) return
  if (!(globalThis as { __TL_RENDER_MARKS__?: boolean }).__TL_RENDER_MARKS__) return
  try {
    performance.mark(`tl.render.${name}`)
  } catch {
    // ignore
  }
}

let perfMeasureCounter = 0

export function withPerfMeasure<T>(name: string, fn: () => T): T {
  if (!HAS_PERF || !(globalThis as { __TL_PERF__?: boolean }).__TL_PERF__) return fn()
  const unique = ++perfMeasureCounter
  const startMark = `${name}:s:${unique}`
  const endMark = `${name}:e:${unique}`
  try {
    performance.mark(startMark)
  } catch {
    return fn()
  }
  try {
    return fn()
  } finally {
    try {
      performance.mark(endMark)
      performance.measure(name, startMark, endMark)
      performance.clearMarks(startMark)
      performance.clearMarks(endMark)
    } catch {
      // ignore
    }
  }
}
