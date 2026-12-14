import type { CompositionInputProps } from '@/types/export'
import { getHostBridge } from '@/studio/desktop/bridge'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { dataUrlToBlob } from '@/shared/utils/data-url'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { proxyService } from '@/features/media-library/services/proxy-service'
import { useCompositionsStore } from '@/features/preview/deps/timeline-contract'
import { uiKeyframesToCanonical21 } from '@/features/timeline/stores/session-patch'

export interface CompositionRendererInstance {
  dispose(): void
  warmGpuPipeline(): Promise<void> | void
  preload(options?: {
    priorityFrame?: number
    priorityFrames?: number[]
    onPriorityMediaReady?: () => void
    signal?: AbortSignal
  }): Promise<void>
  renderFrame(frame: number): Promise<void>
}

export {
  getItemRenderTimelineSpan,
  isFrameInsideSourceTimeRamp,
  resolveAATransitionRamps,
  resolveTransitionRenderTimelineSpan,
  resolveVideoRenderSourceTimeSeconds,
} from '@/infrastructure/export/render-span'

function buildNativeProjectJson(
  input: CompositionInputProps,
  width: number,
  height: number,
  useProxyMedia: boolean,
): { projectJson: string; mediaFiles: Record<string, string> } {
  const items: unknown[] = []
  const tracks = input.tracks.map((track) => {
    const { items: trackItems, ...trackRest } = track as typeof track & { items?: unknown[] }
    if (Array.isArray(trackItems)) {
      for (const rawItem of trackItems) {
        if (!rawItem || typeof rawItem !== 'object') continue
        const { src: _src, thumbnailUrl: _thumb, ...rest } = rawItem as Record<string, unknown>
        items.push(rest)
      }
    }
    return trackRest
  })

  const compositions = useCompositionsStore.getState().compositions.map((comp) => ({
    ...comp,
    tracks: comp.tracks.map((t) => {
      const { items: _ignored, ...rest } = t as typeof t & { items?: unknown[] }
      return rest
    }),
  }))

  const mediaState = useMediaLibraryStore.getState()
  const allItems: unknown[] = [
    ...items,
    ...useCompositionsStore.getState().compositions.flatMap((c) => c.items),
  ]
  const baseMedia = buildProjectMediaMap(
    mediaState.mediaItems,
    getWorkspaceRoot(),
    undefined,
    allItems,
  )
  const mediaFiles: Record<string, string> = { ...baseMedia }
  if (useProxyMedia) {
    for (const mediaId of Object.keys(mediaFiles)) {
      const proxyPath = proxyService.getNativeProxyPath(mediaId)
      if (proxyPath) mediaFiles[mediaId] = proxyPath
    }
  }

  const projectJson = JSON.stringify({
    schemaVersion: '2.1',
    id: 'inline-composition-preview',
    name: 'Inline Preview',
    metadata: {
      width,
      height,
      fps: input.fps || 30,
      backgroundColor: input.backgroundColor || '#000000',
    },
    ...(Object.keys(mediaFiles).length > 0 ? { media: mediaFiles } : {}),
    timeline: {
      masterBusDb: input.masterBusDb ?? 0,
      ...(input.busAudioEq ? { busAudioEq: input.busAudioEq } : {}),
      tracks,
      items,
      transitions: input.transitions ?? [],
      keyframes: uiKeyframesToCanonical21(input.keyframes ?? []),
      compositions: compositions.map((comp) =>
        Array.isArray((comp as { keyframes?: unknown[] }).keyframes)
          ? {
              ...comp,
              keyframes: uiKeyframesToCanonical21((comp as { keyframes: unknown[] }).keyframes),
            }
          : comp,
      ),
    },
  })

  return { projectJson, mediaFiles }
}

export const importCompositionRenderer = async (): Promise<{
  createCompositionRenderer: (
    input: unknown,
    offscreen: OffscreenCanvas,
    ctx: OffscreenCanvasRenderingContext2D,
    options?: unknown,
  ) => Promise<CompositionRendererInstance>
}> => {
  const renderProjectFrame = getHostBridge()?.media?.renderProjectFrame
  if (!renderProjectFrame) {
    throw new Error('Native composition frame renderer is unavailable in this host')
  }

  return {
    createCompositionRenderer: async (rawInput, offscreen, ctx, rawOptions) => {
      const input = rawInput as CompositionInputProps
      const opts = (rawOptions ?? {}) as { useProxyMedia?: boolean }
      const { projectJson, mediaFiles } = buildNativeProjectJson(
        input,
        Math.max(2, offscreen.width),
        Math.max(2, offscreen.height),
        Boolean(opts.useProxyMedia),
      )
      let disposed = false

      const drawFrame = async (frame: number) => {
        if (disposed) return
        const targetFrame = Math.max(0, Math.round(frame))
        const dataUrl = await renderProjectFrame(projectJson, targetFrame, mediaFiles)
        if (disposed) return
        const blob = dataUrlToBlob(dataUrl)
        const bitmap = await createImageBitmap(blob)
        try {
          if (disposed) return
          ctx.clearRect(0, 0, offscreen.width, offscreen.height)
          ctx.drawImage(bitmap, 0, 0, offscreen.width, offscreen.height)
        } finally {
          bitmap.close()
        }
      }

      return {
        dispose() {
          disposed = true
        },
        warmGpuPipeline() {
          // Native engine compiles pipelines lazily inside the worker.
        },
        async preload(preloadOpts) {
          if (disposed || preloadOpts?.signal?.aborted) return
          const first = preloadOpts?.priorityFrame ?? preloadOpts?.priorityFrames?.[0]
          if (first !== undefined) {
            await drawFrame(first)
            preloadOpts?.onPriorityMediaReady?.()
          }
        },
        renderFrame: drawFrame,
      }
    },
  }
}
