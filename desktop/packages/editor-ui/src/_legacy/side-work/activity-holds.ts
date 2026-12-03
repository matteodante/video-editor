/**
 * Holds the side-work scheduler while the pilot plays or exports: the editor's playback store and render queue say
 * when. The stores are loaded on demand, so the producers that use the scheduler do not import them statically.
 */
import type { SideWorkScheduler } from './scheduler'

export function startActivityHolds(scheduler: SideWorkScheduler): void {
  void import('@/shared/state/playback')
    .then(({ usePlaybackStore }) => {
      const apply = (state: { isPlaying: boolean; previewFrame: number | null }) => {
        scheduler.setHeld('playback', state.isPlaying)
        scheduler.setHeld('scrub', state.previewFrame !== null)
      }
      apply(usePlaybackStore.getState())
      usePlaybackStore.subscribe((state) => apply(state))
    })
    .catch(() => {})
  void import('@/shared/state/preview-cache')
    .then(({ usePreviewCacheStore }) => {
      const apply = (state: { active: boolean }) => {
        scheduler.setHeld('ram-preview', state.active)
      }
      apply(usePreviewCacheStore.getState())
      usePreviewCacheStore.subscribe((state) => apply(state))
    })
    .catch(() => {})
  void import('@/features/export/stores/render-queue-store')
    .then(({ useRenderQueueStore }) => {
      const apply = (rendering: boolean) => scheduler.setHeld('export', rendering)
      const rendering = (jobs: Array<{ status: string }>) =>
        jobs.some((j) => j.status === 'rendering')
      apply(rendering(useRenderQueueStore.getState().jobs))
      useRenderQueueStore.subscribe((state) => apply(rendering(state.jobs)))
    })
    .catch(() => {})
}
