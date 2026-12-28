import type { SideWorkScheduler } from './scheduler'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePreviewCacheStore } from '@/shared/state/preview-cache'
import { useRenderQueueStore } from '@/features/export/stores/render-queue-store'

export function startActivityHolds(scheduler: SideWorkScheduler): void {
  const applyPlayback = (state: { isPlaying: boolean; previewFrame: number | null }) => {
    scheduler.setHeld('playback', state.isPlaying)
    scheduler.setHeld('scrub', state.previewFrame !== null)
  }
  applyPlayback(usePlaybackStore.getState())
  usePlaybackStore.subscribe((state) => applyPlayback(state))

  const applyCache = (state: { active: boolean }) => {
    scheduler.setHeld('ram-preview', state.active)
  }
  applyCache(usePreviewCacheStore.getState())
  usePreviewCacheStore.subscribe((state) => applyCache(state))

  const applyExport = (rendering: boolean) => scheduler.setHeld('export', rendering)
  const isRendering = (jobs: Array<{ status: string }>) =>
    jobs.some((j) => j.status === 'rendering')
  applyExport(isRendering(useRenderQueueStore.getState().jobs))
  useRenderQueueStore.subscribe((state) => applyExport(isRendering(state.jobs)))
}
