import { create } from 'zustand'

import { getZoomToFitLevel } from '../utils/timeline-layout'
import { usePlaybackStore } from '@/shared/state/playback'

interface ZoomState {
  level: number
  pixelsPerSecond: number
  contentLevel: number
  contentPixelsPerSecond: number
  isZoomInteracting: boolean
}

interface ZoomActions {
  beginZoomGesture: () => void
  endZoomGesture: () => void
  setZoomLevel: (level: number) => void
  setZoomLevelImmediate: (level: number) => void
  setZoomLevelSynchronized: (level: number) => void
  zoomIn: () => void
  zoomOut: () => void
  zoomToFit: (containerWidth: number, contentDurationSeconds: number) => void
}

interface SettledZoomState {
  contentLevel: number
  contentPixelsPerSecond: number
}

export const useSettledZoomStore = create<SettledZoomState>(() => ({
  contentLevel: 1,
  contentPixelsPerSecond: 100,
}))

const VISUAL_ZOOM_THROTTLE_MS = 120
const CONTENT_ZOOM_SETTLE_MS = 200
const PLAYBACK_CONTENT_ZOOM_COMMIT_DEADLINE_MS = 200
let lastVisualZoomUpdate = 0
let pendingVisualZoomLevel: number | null = null
let pendingContentZoomLevel: number | null = null
let visualZoomThrottleTimeout: ReturnType<typeof setTimeout> | null = null
let contentZoomSettleTimeout: ReturnType<typeof setTimeout> | null = null
let contentZoomCommitRaf: number | null = null
let contentZoomCommitIdleCallback: number | null = null
let contentZoomCommitDeadlineTimeout: ReturnType<typeof setTimeout> | null = null
let activeZoomGestureCount = 0

function zoomLevelToPixelsPerSecond(level: number): number {
  return level * 100
}

function clearVisualZoomThrottle() {
  if (visualZoomThrottleTimeout) {
    clearTimeout(visualZoomThrottleTimeout)
    visualZoomThrottleTimeout = null
  }
}

function clearContentZoomSettleTimeout() {
  if (contentZoomSettleTimeout) {
    clearTimeout(contentZoomSettleTimeout)
    contentZoomSettleTimeout = null
  }
  if (contentZoomCommitRaf !== null) {
    if (typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(contentZoomCommitRaf)
    }
    contentZoomCommitRaf = null
  }
  if (contentZoomCommitIdleCallback !== null) {
    if (typeof cancelIdleCallback === 'function') {
      cancelIdleCallback(contentZoomCommitIdleCallback)
    }
    contentZoomCommitIdleCallback = null
  }
  if (contentZoomCommitDeadlineTimeout !== null) {
    clearTimeout(contentZoomCommitDeadlineTimeout)
    contentZoomCommitDeadlineTimeout = null
  }
}

function setVisualZoom(
  set: (partial: Partial<ZoomState>) => void,
  level: number,
  isZoomInteracting: boolean,
) {
  set({
    level,
    pixelsPerSecond: zoomLevelToPixelsPerSecond(level),
    isZoomInteracting,
  })
}

function flushPendingVisualZoom(set: (partial: Partial<ZoomState>) => void) {
  if (pendingVisualZoomLevel === null) return

  clearVisualZoomThrottle()
  lastVisualZoomUpdate = performance.now()
  const nextLevel = pendingVisualZoomLevel
  pendingVisualZoomLevel = null
  setVisualZoom(set, nextLevel, true)
}

function commitPendingContentZoom(set: (partial: Partial<ZoomState>) => void) {
  contentZoomCommitRaf = null
  contentZoomCommitIdleCallback = null
  if (contentZoomCommitDeadlineTimeout !== null) {
    clearTimeout(contentZoomCommitDeadlineTimeout)
    contentZoomCommitDeadlineTimeout = null
  }
  if (pendingContentZoomLevel === null) {
    set({ isZoomInteracting: false })
    return
  }

  const settledLevel = pendingContentZoomLevel
  pendingContentZoomLevel = null
  flushPendingVisualZoom(set)
  set({
    level: settledLevel,
    pixelsPerSecond: zoomLevelToPixelsPerSecond(settledLevel),
    contentLevel: settledLevel,
    contentPixelsPerSecond: zoomLevelToPixelsPerSecond(settledLevel),
    isZoomInteracting: false,
  })
}

function schedulePlaybackAwareContentCommit(set: (partial: Partial<ZoomState>) => void) {
  if (
    !usePlaybackStore.getState().isPlaying ||
    typeof requestAnimationFrame !== 'function' ||
    typeof requestIdleCallback !== 'function'
  ) {
    commitPendingContentZoom(set)
    return
  }

  contentZoomCommitRaf = requestAnimationFrame(() => {
    contentZoomCommitRaf = null
    const commitFromIdle = () => {
      contentZoomCommitIdleCallback = null
      commitPendingContentZoom(set)
    }
    contentZoomCommitIdleCallback = requestIdleCallback(commitFromIdle, {
      timeout: PLAYBACK_CONTENT_ZOOM_COMMIT_DEADLINE_MS,
    })
    contentZoomCommitDeadlineTimeout = setTimeout(() => {
      contentZoomCommitDeadlineTimeout = null
      if (contentZoomCommitIdleCallback !== null && typeof cancelIdleCallback === 'function') {
        cancelIdleCallback(contentZoomCommitIdleCallback)
        contentZoomCommitIdleCallback = null
      }
      commitPendingContentZoom(set)
    }, PLAYBACK_CONTENT_ZOOM_COMMIT_DEADLINE_MS)
  })
}

function scheduleContentZoomCommit(set: (partial: Partial<ZoomState>) => void) {
  clearContentZoomSettleTimeout()
  if (activeZoomGestureCount > 0) {
    return
  }
  contentZoomSettleTimeout = setTimeout(() => {
    contentZoomSettleTimeout = null
    schedulePlaybackAwareContentCommit(set)
  }, CONTENT_ZOOM_SETTLE_MS)
}

function stageContentZoomCommit(
  set: (partial: Partial<ZoomState>) => void,
  level: number,
  interactionAlreadyStarted = false,
) {
  pendingContentZoomLevel = level
  if (!interactionAlreadyStarted) {
    set({ isZoomInteracting: true })
  }
  scheduleContentZoomCommit(set)
}

function applySynchronizedZoom(
  set: (partial: Partial<ZoomState> | ((state: ZoomState) => Partial<ZoomState>)) => void,
  level: number,
) {
  pendingVisualZoomLevel = null
  pendingContentZoomLevel = null
  clearVisualZoomThrottle()
  clearContentZoomSettleTimeout()
  lastVisualZoomUpdate = performance.now()
  const pixelsPerSecond = zoomLevelToPixelsPerSecond(level)
  set({
    level,
    pixelsPerSecond,
    contentLevel: level,
    contentPixelsPerSecond: pixelsPerSecond,
    isZoomInteracting: false,
  })
}

export const useZoomStore = create<ZoomState & ZoomActions>((set, get) => ({
  level: 1,
  pixelsPerSecond: 100,
  contentLevel: 1,
  contentPixelsPerSecond: 100,
  isZoomInteracting: false,

  beginZoomGesture: () => {
    activeZoomGestureCount += 1
    clearContentZoomSettleTimeout()
    if (!get().isZoomInteracting) {
      set({ isZoomInteracting: true })
    }
  },
  endZoomGesture: () => {
    if (activeZoomGestureCount > 0) {
      activeZoomGestureCount -= 1
    }
    if (activeZoomGestureCount > 0) {
      return
    }
    if (pendingContentZoomLevel !== null) {
      clearContentZoomSettleTimeout()
      commitPendingContentZoom(set)
    } else if (get().isZoomInteracting) {
      set({ isZoomInteracting: false })
    }
  },
  setZoomLevel: (level) => {
    const now = performance.now()
    pendingVisualZoomLevel = level
    stageContentZoomCommit(set, level)

    if (now - lastVisualZoomUpdate >= VISUAL_ZOOM_THROTTLE_MS) {
      lastVisualZoomUpdate = now
      setVisualZoom(set, level, true)
      pendingVisualZoomLevel = null
      return
    }

    if (!visualZoomThrottleTimeout) {
      visualZoomThrottleTimeout = setTimeout(
        () => {
          visualZoomThrottleTimeout = null
          if (pendingVisualZoomLevel !== null) {
            const nextLevel = pendingVisualZoomLevel
            pendingVisualZoomLevel = null
            lastVisualZoomUpdate = performance.now()
            setVisualZoom(set, nextLevel, true)
          }
        },
        VISUAL_ZOOM_THROTTLE_MS - (now - lastVisualZoomUpdate),
      )
    }
  },

  setZoomLevelImmediate: (level) => {
    clearVisualZoomThrottle()
    pendingVisualZoomLevel = null
    lastVisualZoomUpdate = performance.now()
    setVisualZoom(set, level, true)
    stageContentZoomCommit(set, level, true)
  },
  setZoomLevelSynchronized: (level) => {
    applySynchronizedZoom(set, level)
  },
  zoomIn: () => {
    const newLevel = Math.min(get().level * 1.1, 50)
    applySynchronizedZoom(set, newLevel)
  },
  zoomOut: () => {
    const newLevel = Math.max(get().level / 1.1, 0.01)
    applySynchronizedZoom(set, newLevel)
  },
  zoomToFit: (containerWidth, contentDurationSeconds) => {
    const newLevel = getZoomToFitLevel(containerWidth, contentDurationSeconds)
    applySynchronizedZoom(set, newLevel)
  },
}))

useZoomStore.subscribe((state, previousState) => {
  if (
    state.contentLevel === previousState.contentLevel &&
    state.contentPixelsPerSecond === previousState.contentPixelsPerSecond
  ) {
    return
  }
  useSettledZoomStore.setState({
    contentLevel: state.contentLevel,
    contentPixelsPerSecond: state.contentPixelsPerSecond,
  })
})

let _zoomTo100Handler: ((centerFrame: number) => void) | null = null

export function registerZoomTo100(handler: ((centerFrame: number) => void) | null) {
  _zoomTo100Handler = handler
}

export function getZoomTo100Handler() {
  return _zoomTo100Handler
}

export function _resetZoomStoreForTest() {
  clearVisualZoomThrottle()
  clearContentZoomSettleTimeout()
  pendingVisualZoomLevel = null
  pendingContentZoomLevel = null
  activeZoomGestureCount = 0
  lastVisualZoomUpdate = 0
  useZoomStore.setState({
    level: 1,
    pixelsPerSecond: 100,
    contentLevel: 1,
    contentPixelsPerSecond: 100,
    isZoomInteracting: false,
  })
}
