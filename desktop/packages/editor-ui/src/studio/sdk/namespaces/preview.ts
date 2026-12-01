/**
 * `studio.preview`: playback resolution control (M8b: preview caching is handled natively in Rust `Videos`).
 */

import { usePlaybackStore } from '@/shared/state/playback'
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
      const startFrame = range?.startFrame ?? 0
      const endFrame = range?.endFrame ?? startFrame
      return {
        status: 'done',
        startFrame,
        endFrame,
        renderedFrames: 0,
        seconds: 0,
      }
    },

    prerendered() {
      return {
        ranges: [],
        bytes: 0,
        running: null,
        last: null,
      }
    },

    cancelPrerender(): void {},

    clearPrerender(): void {},
  }
}
