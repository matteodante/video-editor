import { create } from 'zustand'
import type { HostBridge, RamCacheRange, RamCacheStatus } from '@editor/host-bridge'
import { usePlaybackStore } from '@/shared/state/playback'

export interface LastPrerenderSummary {
  status: 'done' | 'cancelled' | 'stopped'
  reason?: 'changed' | 'full' | 'unsupported' | 'error'
  startFrame: number
  endFrame: number
  renderedFrames: number
  seconds: number
}

export interface PreviewCacheState extends RamCacheStatus {
  /** Frame where the latest completed or active RAM preview started (used for After Effects-style replay). */
  lastOriginFrame: number | null
  /** When wrapping an un-bounded full-project pre-render from origin > 0, the [0..pendingWrapEnd) tail to fill next. */
  pendingWrapEnd: number | null
  lastResult: LastPrerenderSummary | null
  setStatus: (status: RamCacheStatus) => void
  reset: () => void
}

export interface StartRamPreviewOptions {
  /** After caching `[from..end)`, automatically continue from `0..from` so the whole timeline is covered. */
  wrapBeforeOrigin?: boolean
  /** Keep the user's original replay start frame (`lastOriginFrame`) instead of overwriting it with `from`. */
  preserveOrigin?: boolean
}

const INITIAL_STATUS: RamCacheStatus = {
  cachedRanges: [],
  cachedFrames: 0,
  budgetBytes: 0,
  usedBytes: 0,
  active: false,
  state: 'idle',
  currentFrame: null,
  rangeStart: 0,
  rangeEnd: 0,
  totalFrames: 0,
  version: 0,
}

let activeStartedAtMs: number | null = null
let activeStartCachedFrames = 0
let suppressNextPauseStop = false

function getEditorHost(): HostBridge | undefined {
  if (typeof window === 'undefined') return undefined
  return (window as unknown as { editorHost?: HostBridge }).editorHost
}

export function consumeRamPreviewPauseTransition(): boolean {
  if (!suppressNextPauseStop) return false
  suppressNextPauseStop = false
  return true
}

export async function startRamPreviewSession(
  from: number,
  end?: number,
  options?: StartRamPreviewOptions,
): Promise<number | null> {
  const host = getEditorHost()
  const ramPreview = host?.engine?.ramPreview
  if (!ramPreview) return null
  const safeFrom = Math.max(0, Math.round(from))
  const safeEnd = end !== undefined ? Math.max(safeFrom + 1, Math.round(end)) : undefined
  const preserveOrigin = options?.preserveOrigin === true
  const prevOrigin = usePreviewCacheStore.getState().lastOriginFrame
  const nextOrigin = preserveOrigin ? (prevOrigin ?? safeFrom) : safeFrom
  const nextWrapEnd = !preserveOrigin && options?.wrapBeforeOrigin && safeFrom > 0 ? safeFrom : null
  const wasPlaying = usePlaybackStore.getState().isPlaying
  if (wasPlaying) {
    suppressNextPauseStop = true
    usePlaybackStore.getState().pause()
  }
  try {
    usePreviewCacheStore.setState({
      lastOriginFrame: nextOrigin,
      pendingWrapEnd: nextWrapEnd,
    })
    const req = await ramPreview(safeFrom, safeEnd)
    if (!req) {
      usePreviewCacheStore.setState({ pendingWrapEnd: null })
      if (wasPlaying) {
        host?.playback?.stop?.()
      }
      return null
    }
    return req
  } catch (err) {
    usePreviewCacheStore.setState({ pendingWrapEnd: null })
    if (wasPlaying) {
      host?.playback?.stop?.()
    }
    throw err
  } finally {
    suppressNextPauseStop = false
  }
}

export function cancelRamPreviewSession(): void {
  usePreviewCacheStore.setState({ pendingWrapEnd: null })
  getEditorHost()?.playback?.stop?.()
}

export async function clearRamPreviewCache(): Promise<void> {
  const clear = getEditorHost()?.engine?.clearRamCache
  if (clear) {
    await clear()
  }
  usePreviewCacheStore.getState().reset()
}

export const usePreviewCacheStore = create<PreviewCacheState>((set) => ({
  ...INITIAL_STATUS,
  lastOriginFrame: null,
  pendingWrapEnd: null,
  lastResult: null,
  setStatus: (status) =>
    set((prev) => {
      let nextLastResult = prev.lastResult
      let nextPendingWrapEnd = prev.pendingWrapEnd
      if (status.active && !prev.active) {
        activeStartedAtMs = performance.now()
        activeStartCachedFrames = status.cachedFrames
      } else if (!status.active && prev.active) {
        const elapsedSec =
          activeStartedAtMs !== null ? Math.max(0, (performance.now() - activeStartedAtMs) / 1000) : 0
        activeStartedAtMs = null
        const renderedFrames = Math.max(0, status.cachedFrames - activeStartCachedFrames)
        if (status.state === 'done') {
          nextLastResult = {
            status: 'done',
            startFrame: status.rangeStart,
            endFrame: status.rangeEnd,
            renderedFrames,
            seconds: Math.round(elapsedSec * 100) / 100,
          }
        } else if (status.state === 'full') {
          nextPendingWrapEnd = null
          nextLastResult = {
            status: 'stopped',
            reason: 'full',
            startFrame: status.rangeStart,
            endFrame: status.rangeEnd,
            renderedFrames,
            seconds: Math.round(elapsedSec * 100) / 100,
          }
        } else if (status.state === 'cancelled') {
          nextPendingWrapEnd = null
          nextLastResult = {
            status: 'cancelled',
            startFrame: status.rangeStart,
            endFrame: status.rangeEnd,
            renderedFrames,
            seconds: Math.round(elapsedSec * 100) / 100,
          }
        }
      }
      return {
        ...status,
        lastOriginFrame: status.active ? (prev.lastOriginFrame ?? status.rangeStart) : prev.lastOriginFrame,
        pendingWrapEnd: nextPendingWrapEnd,
        lastResult: nextLastResult,
      }
    }),
  reset: () => {
    activeStartedAtMs = null
    activeStartCachedFrames = 0
    suppressNextPauseStop = false
    set({
      ...INITIAL_STATUS,
      lastOriginFrame: null,
      pendingWrapEnd: null,
      lastResult: null,
    })
  },
}))

export type { RamCacheRange, RamCacheStatus }
