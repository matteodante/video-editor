/**
 * `studio.preview`: playback resolution and native Rust RAM Preview control.
 */

import { usePlaybackStore } from '@/shared/state/playback'
import {
  cancelRamPreviewSession,
  clearRamPreviewCache,
  startRamPreviewSession,
  usePreviewCacheStore,
} from '@/shared/state/preview-cache'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { isPreviewQualityLevel, PREVIEW_QUALITY_LEVELS } from '@/studio/preview/quality'
import type {
  PrerenderRangeInput,
  PrerenderResult,
  PreviewApi,
  PreviewQualityLevel,
} from '../types'
import { invalidArgumentError } from '../errors'

export function createPreviewApi(): PreviewApi {
  return {
    quality(): PreviewQualityLevel {
      const quality = usePlaybackStore.getState().previewQuality
      return isPreviewQualityLevel(quality) ? quality : 0.25
    },

    setQuality(quality: PreviewQualityLevel): void {
      if (!isPreviewQualityLevel(quality)) {
        throw invalidArgumentError({
          method: 'preview.setQuality',
          argument: 'quality',
          expectation: `one of ${PREVIEW_QUALITY_LEVELS.join(', ')}`,
          value: quality,
        })
      }
      usePlaybackStore.getState().setPreviewQuality(quality)
    },

    async prerender(range?: PrerenderRangeInput): Promise<PrerenderResult> {
      const totalFrames = useItemsStore
        .getState()
        .items.reduce((max, item) => Math.max(max, item.from + item.durationInFrames), 0)
      const startFrame = Math.max(0, Math.round(range?.startFrame ?? 0))
      const endFrame = Math.max(startFrame, Math.round(range?.endFrame ?? totalFrames))
      if (endFrame <= startFrame) {
        return {
          status: 'done',
          startFrame,
          endFrame,
          renderedFrames: 0,
          seconds: 0,
        }
      }
      const cache = usePreviewCacheStore.getState()
      if (cache.active) {
        return {
          status: 'stopped',
          reason: 'error',
          detail: 'A preview render is already running.',
          startFrame,
          endFrame,
          renderedFrames: 0,
          seconds: 0,
        }
      }

      const initialCached = cache.cachedFrames
      const initialVersion = cache.version
      const startedAt = performance.now()
      let resolved = false
      let sawActive = false
      let resolvePromise!: (value: PrerenderResult) => void
      const donePromise = new Promise<PrerenderResult>((resolve) => {
        resolvePromise = resolve
      })
      const finishFromState = (s: ReturnType<typeof usePreviewCacheStore.getState>): PrerenderResult => {
        const seconds = Math.round(((performance.now() - startedAt) / 1000) * 100) / 100
        const renderedFrames = s.lastResult?.renderedFrames ?? Math.max(0, s.cachedFrames - initialCached)
        if (s.state === 'full') {
          return {
            status: 'stopped',
            reason: 'full',
            startFrame,
            endFrame,
            renderedFrames,
            seconds,
          }
        }
        if (s.state === 'cancelled') {
          return {
            status: 'cancelled',
            startFrame,
            endFrame,
            renderedFrames,
            seconds,
          }
        }
        return {
          status: 'done',
          startFrame,
          endFrame,
          renderedFrames,
          seconds,
        }
      }
      const unsub = usePreviewCacheStore.subscribe((s) => {
        if (resolved) return
        if (s.active) {
          sawActive = true
          return
        }
        if (sawActive && s.state === 'idle') {
          resolved = true
          unsub()
          resolvePromise(finishFromState({ ...s, state: 'cancelled' }))
          return
        }
        if (
          sawActive ||
          (s.version !== initialVersion &&
            (s.state === 'done' || s.state === 'full' || s.state === 'cancelled'))
        ) {
          resolved = true
          unsub()
          resolvePromise(finishFromState(s))
        }
      })

      let req: number | null = null
      try {
        req = await startRamPreviewSession(startFrame, endFrame)
      } catch (err) {
        if (!resolved) {
          resolved = true
          unsub()
          return {
            status: 'stopped',
            reason: 'error',
            detail: err instanceof Error ? err.message : String(err),
            startFrame,
            endFrame,
            renderedFrames: 0,
            seconds: 0,
          }
        }
      }
      if (req === null) {
        if (!resolved) {
          resolved = true
          unsub()
          return {
            status: 'stopped',
            reason: 'error',
            detail: 'Native RAM preview is unavailable in this host.',
            startFrame,
            endFrame,
            renderedFrames: 0,
            seconds: 0,
          }
        }
      }
      const current = usePreviewCacheStore.getState()
      if (
        !resolved &&
        !current.active &&
        current.version !== initialVersion &&
        (current.state === 'done' || current.state === 'full' || current.state === 'cancelled')
      ) {
        resolved = true
        unsub()
        return finishFromState(current)
      }
      return await donePromise
    },

    prerendered() {
      const s = usePreviewCacheStore.getState()
      const total = Math.max(0, s.rangeEnd - s.rangeStart)
      const done =
        s.active && s.currentFrame !== null
          ? Math.max(0, Math.min(total, s.currentFrame - s.rangeStart))
          : 0
      return {
        ranges: s.cachedRanges.map((r) => ({ startFrame: r.start, endFrame: r.end })),
        bytes: s.usedBytes,
        running: s.active
          ? {
              startFrame: s.rangeStart,
              endFrame: s.rangeEnd,
              done,
              total,
            }
          : null,
        last: s.lastResult,
      }
    },

    cancelPrerender(): void {
      cancelRamPreviewSession()
    },

    clearPrerender(): void {
      void clearRamPreviewCache()
    },
  }
}
