import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { create } from 'zustand'
import type { HostBridge, RamCacheStatus } from '@editor/host-bridge'
import { usePlaybackStore } from '@/shared/state/playback'

interface LastPrerenderSummary {
  status: 'done' | 'cancelled' | 'stopped'
  reason?: 'changed' | 'full' | 'unsupported' | 'error'
  startFrame: number
  endFrame: number
  renderedFrames: number
  seconds: number
}

export interface PreviewCacheState extends RamCacheStatus {
  lastOriginFrame: number | null
  pendingWrapEnd: number | null
  lastResult: LastPrerenderSummary | null
  setStatus: (status: RamCacheStatus) => void
  reset: () => void
}

export interface StartRamPreviewOptions {
  wrapBeforeOrigin?: boolean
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
    const view = usePreviewBridgeStore.getState().mainPreview
    const req = view
      ? await ramPreview(view.toMain(safeFrom), safeEnd === undefined ? view.end : view.toMain(safeEnd - 1) + 1)
      : await ramPreview(safeFrom, safeEnd)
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

