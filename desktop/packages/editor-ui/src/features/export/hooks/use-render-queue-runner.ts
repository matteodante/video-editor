import { useEffect } from 'react'
import { createLogger, createOperationId } from '@/shared/logging/logger'
import { getEditorExtensions } from '@/extensions'
import { getNextQueuedJob, useRenderQueueStore } from '../stores/render-queue-store'
import type { RenderJob } from '../stores/render-queue-store'
import type { ClientRenderResult } from '../deps/renderer'
import { registerJobController, unregisterJobController } from '../utils/render-queue-control'
import { omitsTranscriptSubtitlesFromVideo, sidecarPathFor } from '../utils/export-subtitles'
import { serializeSrt, type SubtitleCue } from '@/shared/utils/subtitles'
import type { CompositionInputProps } from '@/types/export'

const log = createLogger('RenderQueue')

let running = false

/** The transcript captions of a sidecar-mode job as SRT text, or undefined when it has none. */
function sidecarSrt(
  job: RenderJob,
  composition: CompositionInputProps,
  buildCues: (composition: CompositionInputProps) => SubtitleCue[],
): string | undefined {
  if (job.clientSettings.subtitleMode !== 'sidecar') return undefined
  const cues = buildCues(composition)
  return cues.length > 0 ? serializeSrt(cues) : undefined
}

/** Writes `text` as `<video name>.srt` beside the export at workspace-relative `videoRelPath`. */
async function writeSidecarBeside(videoRelPath: string, text: string | undefined): Promise<void> {
  if (text === undefined) return
  const workspace = typeof window !== 'undefined' ? window.editorHost?.workspace : undefined
  if (!workspace) throw new Error('Writing the subtitle file needs the desktop workspace')
  await workspace.writeText(sidecarPathFor(videoRelPath), text)
}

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
      { runRender, buildTranscriptSubtitleCues },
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
    const smartCopy = await trySmartCopyExport(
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

    const { buildNativeProjectPayload } = await import('../deps/renderer')
    const nativePayload = buildNativeProjectPayload({
      inPoint: job.inPoint,
      outPoint: job.outPoint,
      omitTranscriptSubtitles: omitsTranscriptSubtitlesFromVideo(job.clientSettings.subtitleMode),
    })

    const { result, renderPath, fallbackReason } = await runRender({
      clientSettings: job.clientSettings,
      exportMode: job.exportMode,
      composition,
      signal: controller.signal,
      onProgress: (progress) => useRenderQueueStore.getState().updateJobProgress(job.id, progress),
      outPath: directOutPath,
      nativePayload,
    })
    temporaryResult = result
    if (fallbackReason) event.set('workerFallbackReason', fallbackReason)
    const sidecarText = sidecarSrt(job, composition, buildTranscriptSubtitleCues)

    if (result.directOutput) {
      await writeSidecarBeside(relExportPath, sidecarText)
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
    await writeSidecarBeside(saved.relPath, sidecarText)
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
    const unsubscribe = useRenderQueueStore.subscribe(() => {
      void drain()
    })
    void drain()
    return unsubscribe
  }, [])
}
