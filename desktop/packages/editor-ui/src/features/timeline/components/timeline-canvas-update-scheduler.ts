import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { useZoomStore } from '../stores/zoom-store'

export interface LiveTimelineSnapshot {
  pixelsPerSecond: number
  scrollLeft: number
  viewportWidth: number
}

export function getLiveTimelineSnapshot(): LiveTimelineSnapshot {
  const { pixelsPerSecond } = useZoomStore.getState()
  const { scrollLeft, viewportWidth } = useTimelineViewportStore.getState()
  return {
    pixelsPerSecond,
    scrollLeft,
    viewportWidth,
  }
}

export function parseRequiredFiniteNumber(value: string | undefined): number | null {
  if (value === undefined || value.trim() === '') return null
  const number = Number(value)
  return Number.isFinite(number) ? number : null
}

export function parseOptionalInset(value: string | undefined): number | null {
  if (value === undefined) return 0
  const number = parseRequiredFiniteNumber(value)
  return number !== null && number >= 0 ? number : null
}

interface TimelineCanvasUpdate {
  run: () => void
  minimumIntervalMs: number
}

const pendingUpdates = new Map<object, TimelineCanvasUpdate>()
const lastRunAt = new WeakMap<object, number>()
let scheduledFrame: number | null = null

function runScheduledUpdates(timestamp: number) {
  scheduledFrame = null

  for (const [key, update] of pendingUpdates) {
    const previousRunAt = lastRunAt.get(key)
    if (
      previousRunAt !== undefined &&
      timestamp - previousRunAt + 0.5 < update.minimumIntervalMs
    ) {
      continue
    }

    pendingUpdates.delete(key)
    lastRunAt.set(key, timestamp)
    update.run()
  }

  if (pendingUpdates.size > 0) {
    scheduledFrame = requestAnimationFrame(runScheduledUpdates)
  }
}

export function scheduleTimelineCanvasUpdate(
  key: object,
  run: () => void,
  minimumIntervalMs = 16,
): void {
  pendingUpdates.set(key, {
    run,
    minimumIntervalMs: Math.max(0, minimumIntervalMs),
  })
  if (scheduledFrame === null) {
    scheduledFrame = requestAnimationFrame(runScheduledUpdates)
  }
}

export function cancelTimelineCanvasUpdate(key: object): void {
  pendingUpdates.delete(key)
  if (pendingUpdates.size === 0 && scheduledFrame !== null) {
    cancelAnimationFrame(scheduledFrame)
    scheduledFrame = null
  }
}

