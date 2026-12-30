import { constants, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import { setTimeout as delay } from 'node:timers/promises'
import os from 'node:os'
import path from 'node:path'
import type { NativeRenderQueue, WorkerContext, WorkerReply } from './engine-worker-types'

const RENDER_QUEUE_SIDECARS_FILENAME = 'render-queue-sidecars.json'
const MAX_RENDER_FRAME_DIMENSION = 16384

function parseRenderOutputDimensions(
  rawWidth: unknown,
  rawHeight: unknown,
): { width: number; height: number } | undefined {
  const hasWidth = rawWidth !== undefined && rawWidth !== null
  const hasHeight = rawHeight !== undefined && rawHeight !== null
  if (!hasWidth && !hasHeight) return undefined
  if (!hasWidth || !hasHeight) {
    throw new Error(
      'renderProjectFrame: outputWidth and outputHeight must either both be provided or both be omitted',
    )
  }
  if (
    typeof rawWidth !== 'number' ||
    typeof rawHeight !== 'number' ||
    !Number.isFinite(rawWidth) ||
    !Number.isFinite(rawHeight)
  ) {
    throw new Error('renderProjectFrame: outputWidth and outputHeight must be finite numbers')
  }
  if (
    rawWidth < 2 ||
    rawHeight < 2 ||
    rawWidth > MAX_RENDER_FRAME_DIMENSION ||
    rawHeight > MAX_RENDER_FRAME_DIMENSION
  ) {
    throw new Error(
      `renderProjectFrame: outputWidth (${rawWidth}) and outputHeight (${rawHeight}) must be between 2 and ${MAX_RENDER_FRAME_DIMENSION}`,
    )
  }
  return { width: Math.round(rawWidth), height: Math.round(rawHeight) }
}

function sidecarManifestPathFor(storePath: string): string {
  return path.join(path.dirname(path.resolve(storePath)), RENDER_QUEUE_SIDECARS_FILENAME)
}

function loadRenderQueueSidecars(ctx: WorkerContext, storePath: string): void {
  const { pendingRenderQueueSidecars } = ctx.state
  pendingRenderQueueSidecars.clear()
  const manifestPath = sidecarManifestPathFor(storePath)
  let raw: string
  try {
    raw = readFileSync(manifestPath, 'utf8')
  } catch (err) {
    const code = (err as NodeJS.ErrnoException | undefined)?.code
    if (code !== 'ENOENT') {
      process.stderr.write(
        `[engine-worker] failed to read sidecar manifest ${manifestPath}: ${err instanceof Error ? err.message : String(err)}\n`,
      )
    }
    return
  }
  try {
    const parsed = JSON.parse(raw) as unknown
    const source =
      parsed && typeof parsed === 'object' && 'entries' in parsed && (parsed as { entries?: unknown }).entries && typeof (parsed as { entries?: unknown }).entries === 'object'
        ? ((parsed as { entries: Record<string, unknown> }).entries)
        : parsed && typeof parsed === 'object'
          ? (parsed as Record<string, unknown>)
          : null
    if (!source) return
    for (const [jobId, value] of Object.entries(source)) {
      if (!jobId || !value || typeof value !== 'object') continue
      const entry = value as Record<string, unknown>
      if (typeof entry.path === 'string' && entry.path.trim().length > 0 && typeof entry.content === 'string' && entry.content.length > 0) {
        pendingRenderQueueSidecars.set(jobId, {
          path: entry.path,
          content: entry.content,
          // Older manifests forced overwrite even without consent.
          overwrite: (parsed as { version?: number }).version === 2 && entry.overwrite === true,
        })
      }
    }
  } catch (err) {
    process.stderr.write(
      `[engine-worker] failed to parse sidecar manifest ${manifestPath}: ${err instanceof Error ? err.message : String(err)}\n`,
    )
  }
}

function persistRenderQueueSidecars(ctx: WorkerContext): void {
  const { state } = ctx
  if (!state.renderQueueStorePath) return
  const manifestPath = sidecarManifestPathFor(state.renderQueueStorePath)
  const tmpPath = `${manifestPath}.${process.pid}.${Date.now()}.${++state.sidecarPersistSeq}.tmp`
  try {
    mkdirSync(path.dirname(manifestPath), { recursive: true })
    const payload = JSON.stringify({
      version: 2,
      entries: Object.fromEntries(state.pendingRenderQueueSidecars),
    })
    writeFileSync(tmpPath, payload, 'utf8')
    renameSync(tmpPath, manifestPath)
  } catch (err) {
    try {
      unlinkSync(tmpPath)
    } catch {}
    process.stderr.write(
      `[engine-worker] failed to persist sidecar manifest ${manifestPath}: ${err instanceof Error ? err.message : String(err)}\n`,
    )
  }
}

function defaultSidecarSrtPath(outPath: string): string {
  const parsed = path.parse(outPath)
  return path.join(parsed.dir, `${parsed.name}.srt`)
}

async function writeSidecarFile(
  ctx: WorkerContext,
  targetPath: string,
  content: string,
  overwrite: boolean,
): Promise<void> {
  const dest = path.resolve(targetPath)
  for (let attempt = 0; ; attempt++) {
    const tmp = `${dest}.${process.pid}.${Date.now()}.${++ctx.state.sidecarPersistSeq}.tmp`
    try {
      await fs.mkdir(path.dirname(dest), { recursive: true })
      const file = await fs.open(tmp, 'wx')
      try {
        try {
          await file.writeFile(content, 'utf8')
        } finally {
          await file.close()
        }
        if (overwrite) {
          await fs.rename(tmp, dest)
        } else {
          // Atomic no-replace on APFS/NTFS, exclusive copy on volumes without hard links (exFAT/FAT32/SMB/FUSE).
          await fs.link(tmp, dest).catch(async (err: NodeJS.ErrnoException) => {
            if (!['ENOTSUP', 'EOPNOTSUPP', 'EPERM', 'EINVAL', 'ENOSYS'].includes(err.code ?? '')) throw err
            await fs.copyFile(tmp, dest, constants.COPYFILE_EXCL)
          })
        }
        return
      } finally {
        await fs.unlink(tmp).catch(() => {})
      }
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code
      if (attempt >= 2 || (code !== 'EPERM' && code !== 'EBUSY')) throw error
      await delay(80 * (attempt + 1))
    }
  }
}

// The native queue knows only about video completion. Project the publication
// state into every snapshot and retry just the SRT, never the finished video.
const publications = new WeakMap<object, { error?: string }>()

function flushCompletedSidecars(ctx: WorkerContext, snapshot: Record<string, unknown>): void {
  const { pendingRenderQueueSidecars } = ctx.state
  if (pendingRenderQueueSidecars.size === 0) return
  const jobs = Array.isArray(snapshot.jobs) ? (snapshot.jobs as Array<Record<string, unknown>>) : []
  const liveJobIds = new Set<string>()
  let dirty = false
  for (const [index, job] of jobs.entries()) {
    const id = typeof job.id === 'string' ? job.id : ''
    if (!id) continue
    liveJobIds.add(id)
    const pending = pendingRenderQueueSidecars.get(id)
    if (!pending) continue
    const status = String(job.status ?? '')
    if (status === 'completed') {
      let publication = publications.get(pending)
      if (!publication) {
        const attempt: { error?: string } = {}
        publications.set(pending, attempt)
        publication = attempt
        void writeSidecarFile(ctx, pending.path, pending.content, pending.overwrite).then(
          () => {
            if (pendingRenderQueueSidecars.get(id) !== pending) return
            pendingRenderQueueSidecars.delete(id)
            persistRenderQueueSidecars(ctx)
            emitRenderQueueSnapshot(ctx)
          },
          (err: unknown) => {
            attempt.error = `SRT: ${err instanceof Error ? err.message : String(err)}`
            emitRenderQueueSnapshot(ctx)
          },
        )
      }
      jobs[index] = publication.error
        ? { ...job, status: 'failed', error: publication.error }
        : { ...job, status: 'running', finishedAtMs: null }
    } else if (status === 'cancelled') {
      pendingRenderQueueSidecars.delete(id)
      dirty = true
    }
  }
  for (const id of [...pendingRenderQueueSidecars.keys()]) {
    if (!liveJobIds.has(id)) {
      pendingRenderQueueSidecars.delete(id)
      dirty = true
    }
  }
  if (dirty) {
    persistRenderQueueSidecars(ctx)
  }
}

function emitRenderQueueSnapshot(ctx: WorkerContext): void {
  const { state, port } = ctx
  if (!state.renderQueue) return
  try {
    const snapshot = state.renderQueue.snapshot()
    flushCompletedSidecars(ctx, snapshot)
    port.postMessage({ type: 'renderQueueSnapshot', snapshot })
  } catch {}
}

function ensureRenderQueue(ctx: WorkerContext, storePathRaw?: unknown): NativeRenderQueue {
  const { addon, state } = ctx
  if (state.renderQueue) return state.renderQueue
  if (typeof addon.EngineRenderQueue !== 'function') {
    throw new Error('EngineRenderQueue is not supported by this native addon')
  }
  const candidate =
    typeof storePathRaw === 'string' && storePathRaw.trim().length > 0
      ? storePathRaw.trim()
      : state.renderQueueStorePath ??
        process.env.EDITOR_RENDER_QUEUE_STORE ??
        path.join(os.tmpdir(), 'video-editor-render-queue.json')
  state.renderQueueStorePath = candidate
  loadRenderQueueSidecars(ctx, candidate)
  const queue = new addon.EngineRenderQueue(candidate)
  flushCompletedSidecars(ctx, queue.snapshot())
  queue.subscribe(() => {
    emitRenderQueueSnapshot(ctx)
  })
  state.renderQueue = queue
  return queue
}

export async function handleMediaAndExportMessage(
  ctx: WorkerContext,
  msg: Record<string, unknown>,
  reply: WorkerReply,
): Promise<boolean> {
  const { addon, port, state } = ctx
  switch (msg.type) {
    case 'extractWaveform': {
      const waveform = await addon.extractWaveformFile(
        String(msg.path ?? ''),
        typeof msg.samplesPerSecond === 'number' ? msg.samplesPerSecond : undefined,
      )
      reply({ type: 'extractWaveformResult', waveform })
      return true
    }
    case 'sceneCuts': {
      reply({ type: 'sceneCutsResult', cuts: await addon.sceneCuts(String(msg.path ?? '')) })
      return true
    }
    case 'songBeats': {
      const beats = await addon.songBeats(
        String(msg.path ?? ''),
        String(msg.modelsRoot ?? ''),
        String(msg.runtimePath ?? ''),
      )
      reply({ type: 'songBeatsResult', beats })
      return true
    }
    case 'transcribeMedia': {
      const transcript = await addon.transcribeMedia({
        jobId: String(msg.jobId ?? ''),
        path: String(msg.path ?? ''),
        modelsRoot: String(msg.modelsRoot ?? ''),
        runtimePath: String(msg.runtimePath ?? ''),
        modelId: String(msg.modelId ?? ''),
        language: typeof msg.language === 'string' ? msg.language : undefined,
        allowOverBudget: msg.allowOverBudget === true,
      })
      reply({ type: 'transcribeMediaResult', transcript })
      return true
    }
    case 'transcribeProgress': {
      reply({ type: 'transcribeProgressResult', progress: addon.transcribeProgress(String(msg.jobId ?? '')) })
      return true
    }
    case 'transcribeCancel': {
      reply({ type: 'transcribeCancelResult', cancelled: addon.transcribeCancel(String(msg.jobId ?? '')) })
      return true
    }
    case 'transcribeReservation': {
      reply({
        type: 'transcribeReservationResult',
        reservation: addon.transcribeReservation(String(msg.modelId ?? ''), Number(msg.seconds ?? 0)),
      })
      return true
    }
    case 'subtitlesParse': {
      reply({
        type: 'subtitlesParseResult',
        cues: addon.subtitlesParse(String(msg.text ?? ''), String(msg.format ?? '')),
      })
      return true
    }
    case 'subtitlesWrite': {
      const cues = (msg.cues ?? []) as { start: number; end: number; text: string }[]
      reply({ type: 'subtitlesWriteResult', text: addon.subtitlesWrite(cues, String(msg.format ?? '')) })
      return true
    }
    case 'transcriptPauses': {
      const window = msg.window as { start: number; end: number } | undefined
      reply({
        type: 'transcriptPausesResult',
        pauses: addon.transcriptPauses(String(msg.transcriptJson ?? ''), Number(msg.minGap ?? 0), window ?? undefined),
      })
      return true
    }
    case 'captionsForProject': {
      const projectJson = state.session?.projectJson() ?? state.playback?.projectJson?.()
      if (projectJson === undefined) throw new Error('captionsForProject: the engine session is not open')
      const transcripts = (msg.transcripts ?? []) as { mediaId: string; transcriptJson: string }[]
      reply({ type: 'captionsForProjectResult', cues: addon.captionsForProject(projectJson, transcripts) })
      return true
    }
    case 'visionModels': {
      reply({ type: 'visionModelsResult', models: addon.visionModels(String(msg.modelsRoot ?? '')) })
      return true
    }
    case 'visionInstallPart': {
      addon.visionInstallPart(
        String(msg.modelsRoot ?? ''),
        String(msg.modelId ?? ''),
        String(msg.fileName ?? ''),
      )
      reply({ type: 'visionInstallPartResult' })
      return true
    }
    case 'visionRemoveModel': {
      const removed = addon.visionRemoveModel(String(msg.modelsRoot ?? ''), String(msg.modelId ?? ''))
      reply({ type: 'visionRemoveModelResult', removed })
      return true
    }
    case 'probeMedia': {
      const result = await addon.probeMediaFile(String(msg.path ?? ''))
      reply({ type: 'probeMediaResult', result })
      return true
    }
    case 'extractThumbnail': {
      const outPath = await addon.extractThumbnailFile(
        String(msg.path ?? ''),
        Number(msg.atSeconds ?? 0),
        Number(msg.width ?? 320),
        Number(msg.height ?? 180),
        String(msg.outPath ?? ''),
      )
      reply({ type: 'extractThumbnailResult', outPath })
      return true
    }
    case 'extractFilmstrip': {
      const tiles = await addon.extractFilmstripFiles(
        String(msg.path ?? ''),
        Array.isArray(msg.timestamps) ? (msg.timestamps as number[]) : [],
        Number(msg.tileWidth ?? 160),
        Number(msg.tileHeight ?? 90),
        String(msg.outDir ?? ''),
      )
      reply({ type: 'extractFilmstripResult', tiles })
      return true
    }
    case 'generateProxy': {
      const mediaId = String(msg.mediaId ?? '')
      let lastSent = -1
      const timer = setInterval(() => {
        const p = addon.proxyProgress(mediaId)
        if (p >= 0 && Math.abs(p - lastSent) >= 0.01) {
          lastSent = p
          port.postMessage({ type: 'proxyProgress', mediaId, progress: p })
        }
      }, 120)
      try {
        const summary = await addon.generateProxyFile(
          mediaId,
          String(msg.source ?? ''),
          String(msg.outPath ?? ''),
        )
        reply({ type: 'generateProxyResult', summary })
      } finally {
        clearInterval(timer)
      }
      return true
    }
    case 'cancelProxy':
      addon.cancelProxyGeneration(String(msg.mediaId ?? ''))
      reply({ type: 'cancelledProxy' })
      return true
    case 'exportCapabilities':
      reply({ type: 'exportCapabilitiesResult', capabilities: addon.exportCapabilities() })
      return true
    case 'builtinColorConfigs':
      reply({ type: 'builtinColorConfigsResult', configs: addon.builtinColorConfigs() })
      return true
    case 'describeColorConfig':
      reply({ type: 'describeColorConfigResult', description: addon.describeColorConfig(String(msg.config ?? '')) })
      return true
    case 'startExport': {
      const jobId = addon.startExport((msg.req as Record<string, unknown>) ?? {})
      reply({ type: 'startExportResult', jobId })
      return true
    }
    case 'exportProgress': {
      const progress = addon.exportProgress(String(msg.jobId ?? ''))
      reply({ type: 'exportProgressResult', progress })
      return true
    }
    case 'cancelExport': {
      const cancelled = addon.cancelExport(String(msg.jobId ?? ''))
      reply({ type: 'cancelExportResult', cancelled })
      return true
    }
    case 'stabilizationMethods':
      reply({ type: 'stabilizationMethodsResult', methods: addon.stabilizationMethods() })
      return true
    case 'probeStabilization':
      reply({
        type: 'probeStabilizationResult',
        result: await addon.probeStabilization(String(msg.path ?? '')),
      })
      return true
    case 'renderProjectFrame': {
      if (typeof addon.renderProjectFrame !== 'function') {
        throw new Error('renderProjectFrame is not supported by this native addon')
      }
      const projectJson = String(msg.projectJson ?? '')
      const rawFrame = Number(msg.frame ?? 0)
      const frame = Number.isFinite(rawFrame) ? Math.max(0, Math.floor(rawFrame)) : 0
      const mediaFiles =
        msg.mediaFiles && typeof msg.mediaFiles === 'object'
          ? (msg.mediaFiles as Record<string, string>)
          : undefined
      const outputDims = parseRenderOutputDimensions(msg.outputWidth, msg.outputHeight)
      const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-project-frame-'))
      const outPath = path.join(tmpDir, 'frame.png')
      try {
        if (outputDims !== undefined) {
          await addon.renderProjectFrame(
            projectJson,
            frame,
            outPath,
            mediaFiles,
            false,
            outputDims.width,
            outputDims.height,
          )
        } else {
          await addon.renderProjectFrame(projectJson, frame, outPath, mediaFiles)
        }
        const png = await fs.readFile(outPath)
        reply({
          type: 'renderProjectFrameResult',
          dataUri: `data:image/png;base64,${png.toString('base64')}`,
        })
      } finally {
        await fs.rm(tmpDir, { recursive: true, force: true }).catch(() => {})
      }
      return true
    }
    case 'collectProjectFiles': {
      if (typeof addon.collectProjectFiles !== 'function') {
        throw new Error('collectProjectFiles is not available in this engine build')
      }
      const rawReq = (msg.request ?? {}) as Record<string, unknown>
      const summary = addon.collectProjectFiles({
        projectJson: String(rawReq.projectJson ?? ''),
        destinationDir: String(rawReq.destinationDir ?? ''),
        mode: String(rawReq.mode ?? 'full'),
        handleFrames: typeof rawReq.handleFrames === 'number' ? rawReq.handleFrames : undefined,
        mediaFiles:
          rawReq.mediaFiles && typeof rawReq.mediaFiles === 'object'
            ? (rawReq.mediaFiles as Record<string, string>)
            : undefined,
        extraSidecars: Array.isArray(rawReq.extraSidecars)
          ? rawReq.extraSidecars.map((entry) => String(entry))
          : undefined,
      })
      reply({ type: 'collectProjectFilesResult', summary })
      return true
    }
    case 'renderQueueSnapshot': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const snapshot = queue.snapshot()
      flushCompletedSidecars(ctx, snapshot)
      reply({ type: 'renderQueueSnapshotResult', snapshot })
      return true
    }
    case 'renderQueueEnqueue': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const rawSpec = (msg.spec ?? {}) as Record<string, unknown>
      const {
        sidecarSrtPath: rawSidecarPath,
        sidecarSrtContent: rawSidecarContent,
        ...nativeSpec
      } = rawSpec
      const job = queue.enqueue(nativeSpec)
      const jobId = typeof job.id === 'string' ? job.id : ''
      if (jobId && typeof rawSidecarContent === 'string' && rawSidecarContent.length > 0) {
        const outPath = String(nativeSpec.outPath ?? '')
        const sidecarPath =
          typeof rawSidecarPath === 'string' && rawSidecarPath.trim().length > 0
            ? rawSidecarPath.trim()
            : defaultSidecarSrtPath(outPath)
        state.pendingRenderQueueSidecars.set(jobId, {
          path: sidecarPath,
          content: rawSidecarContent,
          overwrite: nativeSpec.overwrite === true,
        })
        persistRenderQueueSidecars(ctx)
      }
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueEnqueueResult', job })
      return true
    }
    case 'renderQueueRemove': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const jobId = String(msg.jobId ?? '')
      const removed = queue.remove(jobId)
      if (removed && state.pendingRenderQueueSidecars.delete(jobId)) persistRenderQueueSidecars(ctx)
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueRemoveResult', removed })
      return true
    }
    case 'renderQueueReorder': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const reordered = queue.reorder(String(msg.jobId ?? ''), Number(msg.newIndex ?? 0))
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueReorderResult', reordered })
      return true
    }
    case 'renderQueueMoveJob': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const moved = queue.moveJob(String(msg.jobId ?? ''), Number(msg.delta ?? 0))
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueMoveJobResult', moved })
      return true
    }
    case 'renderQueueSetPaused': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      queue.setPaused(Boolean(msg.paused))
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueSetPausedResult' })
      return true
    }
    case 'renderQueueCancel': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const jobId = String(msg.jobId ?? '')
      const cancelled = queue.cancel(jobId)
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueCancelResult', cancelled })
      return true
    }
    case 'renderQueueRetry': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const id = String(msg.jobId ?? '')
      const pending = state.pendingRenderQueueSidecars.get(id)
      const retried = pending && publications.has(pending)
        ? Boolean(publications.get(pending)?.error) && publications.delete(pending)
        : queue.retry(id)
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueRetryResult', retried })
      return true
    }
    case 'renderQueueClearCompleted': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      const jobs = queue.snapshot().jobs as Array<{ id: string; status: string }>
      const publishing = (job: (typeof jobs)[number]) => {
        const pending = state.pendingRenderQueueSidecars.get(job.id)
        return job.status === 'completed' && pending && !publications.get(pending)?.error
      }
      const cleared = jobs.some(publishing)
        ? jobs.filter((job) => ['completed', 'cancelled', 'failed'].includes(job.status)
            && !publishing(job) && queue.remove(job.id)).length
        : queue.clearCompleted()
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueClearCompletedResult', cleared })
      return true
    }
    case 'renderQueueClearAll': {
      const queue = ensureRenderQueue(ctx, msg.storePath)
      if (state.pendingRenderQueueSidecars.size > 0) {
        state.pendingRenderQueueSidecars.clear()
        persistRenderQueueSidecars(ctx)
      }
      const cleared = queue.clearAll()
      emitRenderQueueSnapshot(ctx)
      reply({ type: 'renderQueueClearAllResult', cleared })
      return true
    }
    default:
      return false
  }
}
