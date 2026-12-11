import { useEffect } from 'react'
import { createLogger, createOperationId } from '@/shared/logging/logger'
import { getEditorExtensions } from '@/extensions'
import { getNextQueuedJob, useRenderQueueStore } from '../stores/render-queue-store'
import type { RenderJob } from '../stores/render-queue-store'
import type { ClientRenderResult } from '../deps/renderer'
import { getNativeRenderQueueBridge } from '../utils/native-render-queue-bridge'
import { registerJobController, unregisterJobController } from '../utils/render-queue-control'
import { prepareSubtitleExport, writeSubtitleSidecar } from '../utils/export-subtitles'

const log = createLogger('RenderQueue')

let running = false

async function renderQueuedJob(job: RenderJob): Promise<void> {
  const store = useRenderQueueStore.getState()
  const opId = createOperationId()
  const event = log.startEvent('render-queue-job', opId)
  event.merge({
    jobId: job.id,
    projectId: job.projectId,
    mode: job.exportMode,
    codec: job.clientSettings.codec,
    container: job.clientSettings.container,
    resolution: `${job.clientSettings.resolution.width}x${job.clientSettings.resolution.height}`,
    inPoint: job.inPoint,
    outPoint: job.outPoint,
    durationFrames: job.durationFrames,
  })

  const controller = new AbortController()
  let temporaryResult: ClientRenderResult | null = null
  registerJobController(job.id, controller)
  store.markRendering(job.id)

  try {
    const [
      { runRender },
      { trySmartCopyExport },
      { convertTimelineToComposition },
      { resolveMediaUrls },
      { saveExportFile },
    ] = await Promise.all([
      import('../deps/renderer'),
      import('../utils/smart-copy'),
      import('../utils/timeline-to-composition'),
      import('@/features/export/deps/media-library'),
      import('@/infrastructure/storage'),
    ])

    const { snapshot } = job
    const hasNativeDeliveryOverrides =
      job.nativeCodec !== undefined ||
      job.hdr !== undefined ||
      (job.alphaMode !== undefined && job.alphaMode !== 'none')
    const smartCopy = hasNativeDeliveryOverrides
      ? { result: null }
      : await trySmartCopyExport(
          {
            settings: job.clientSettings,
            tracks: snapshot.tracks,
            items: snapshot.items,
            transitions: snapshot.transitions,
            keyframes: snapshot.keyframes,
            fps: snapshot.fps,
            width: snapshot.width,
            height: snapshot.height,
            inPoint: job.inPoint,
            outPoint: job.outPoint,
            busAudioEq: snapshot.busAudioEq,
            masterBusDb: snapshot.masterBusDb,
            colorManaged: snapshot.colorManaged,
          },
          controller.signal,
          (progress) => useRenderQueueStore.getState().updateJobProgress(job.id, progress),
        )

    if (smartCopy.result) {
      const saved = await saveExportFile(job.projectId, job.fileName, smartCopy.result.blob)
      useRenderQueueStore.getState().markCompleted(job.id, {
        savedPath: saved.relPath,
        fileName: saved.fileName,
        fileSize: smartCopy.result.fileSize,
      })
      getEditorExtensions().telemetry?.trackExportFinished?.('queue', 'smart-copy', job.clientSettings, job.durationFrames / snapshot.fps)
      event.set('renderPath', 'smart-copy')
      event.success({
        savedPath: saved.relPath,
        fileSize: smartCopy.result.fileSize,
        duration: smartCopy.result.duration,
      })
      return
    }

    const composition = convertTimelineToComposition(
      snapshot.tracks,
      snapshot.items,
      snapshot.transitions,
      snapshot.fps,
      snapshot.width,
      snapshot.height,
      job.inPoint,
      job.outPoint,
      snapshot.keyframes,
      snapshot.backgroundColor,
      snapshot.busAudioEq,
      snapshot.masterBusDb,
    )

    composition.tracks = await resolveMediaUrls(composition.tracks, { useProxy: false })

    const workspace = typeof window !== 'undefined' ? window.editorHost?.workspace : undefined
    let directOutPath: string | undefined
    const relExportPath = `exports/${job.fileName}`
    if (workspace) {
      await workspace.ensureDir('exports')
      directOutPath = await workspace.resolvePath(relExportPath)
    }

    const subtitles = prepareSubtitleExport(job.clientSettings.subtitleMode, composition)
    const { buildNativeProjectPayload } = await import('../deps/renderer')
    const nativePayload = buildNativeProjectPayload({
      snapshot,
      inPoint: job.inPoint,
      outPoint: job.outPoint,
      omitSubtitles: subtitles.omitFromVideo,
    })

    const { result, renderPath, fallbackReason } = await runRender({
      clientSettings: job.clientSettings,
      exportMode: job.exportMode,
      composition,
      signal: controller.signal,
      onProgress: (progress) => useRenderQueueStore.getState().updateJobProgress(job.id, progress),
      outPath: directOutPath,
      nativePayload,
      ...(job.nativeCodec ? { deliveryCodec: job.nativeCodec } : {}),
      ...(job.alphaMode ? { alphaMode: job.alphaMode } : {}),
      ...(job.audioCodec ? { audioCodec: job.audioCodec } : {}),
      ...(job.hdr ? { hdr: job.hdr } : {}),
    })
    temporaryResult = result
    if (fallbackReason) event.set('workerFallbackReason', fallbackReason)

    if (result.directOutput) {
      if (subtitles.sidecarCues) await writeSubtitleSidecar(subtitles.sidecarCues, directOutPath)
      useRenderQueueStore.getState().markCompleted(job.id, {
        savedPath: directOutPath ?? relExportPath,
        fileName: job.fileName,
        fileSize: result.fileSize,
      })
      getEditorExtensions().telemetry?.trackExportFinished?.('queue', 'native', job.clientSettings, job.durationFrames / snapshot.fps)
      event.set('renderPath', renderPath)
      event.success({
        savedPath: directOutPath ?? relExportPath,
        fileSize: result.fileSize,
        duration: result.duration,
      })
      return
    }

    const saved = await saveExportFile(job.projectId, job.fileName, result.blob)
    if (subtitles.sidecarCues) {
      await writeSubtitleSidecar(subtitles.sidecarCues, await workspace?.resolvePath(saved.relPath))
    }
    useRenderQueueStore.getState().markCompleted(job.id, {
      savedPath: saved.relPath,
      fileName: saved.fileName,
      fileSize: result.fileSize,
    })
    getEditorExtensions().telemetry?.trackExportFinished?.('queue', 'browser', job.clientSettings, job.durationFrames / snapshot.fps)

    event.set('renderPath', renderPath)
    event.success({
      savedPath: saved.relPath,
      fileSize: result.fileSize,
      duration: result.duration,
    })
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') {
      useRenderQueueStore.getState().markCancelled(job.id)
      event.set('outcome', 'cancelled')
      log.event('render-queue-job', { opId, jobId: job.id, outcome: 'cancelled' })
    } else {
      const message = err instanceof Error ? err.message : String(err)
      useRenderQueueStore.getState().markFailed(job.id, message)
      event.failure(err)
    }
  } finally {
    try {
      if (temporaryResult) {
        const { releaseTemporaryExportOutput } = await import('../deps/renderer')
        await releaseTemporaryExportOutput(temporaryResult)
      }
    } finally {
      unregisterJobController(job.id)
    }
  }
}

async function drain(): Promise<void> {
  if (running) return
  const state = useRenderQueueStore.getState()
  if (state.isPaused) return
  const job = getNextQueuedJob(state.jobs)
  if (!job) return

  running = true
  try {
    await renderQueuedJob(job)
  } finally {
    running = false
    queueMicrotask(() => void drain())
  }
}

export function useRenderQueueRunner(): void {
  useEffect(() => {
    const bridge = getNativeRenderQueueBridge()
    let unsubscribeNative = () => {}
    let pollTimer: ReturnType<typeof setInterval> | null = null
    if (bridge) {
      void useRenderQueueStore.getState().syncFromNativeQueue()
      if (bridge.subscribe) {
        unsubscribeNative = bridge.subscribe((snapshot) => {
          useRenderQueueStore.getState().applyNativeSnapshot(snapshot)
        })
      } else {
        pollTimer = setInterval(() => {
          const state = useRenderQueueStore.getState()
          if (state.jobs.some((j) => j.managedByNativeQueue && (j.status === 'queued' || j.status === 'rendering'))) {
            void state.syncFromNativeQueue()
          }
        }, 250)
      }
    }
    const unsubscribe = useRenderQueueStore.subscribe(() => {
      void drain()
    })
    void drain()
    return () => {
      unsubscribe()
      unsubscribeNative()
      if (pollTimer !== null) clearInterval(pollTimer)
    }
  }, [])
}
