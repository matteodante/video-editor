import { mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import type { AudioTelemetry } from '@editor/host-bridge'

interface NativeFrame {
  n: number
  tick: number
  revision: number
  request: number
  slot: number
  generation: number
  readyMs: number
  fromCache?: boolean
}

interface NativeRamCacheStatus {
  cachedRanges: Array<{ start: number; end: number }>
  cachedFrames: number
  budgetBytes: number
  usedBytes: number
  active: boolean
  state: string
  currentFrame?: number | null
  rangeStart: number
  rangeEnd: number
  totalFrames: number
  version: number
}

interface NativeScopeFrame {
  mode: string
  slot: number
  generation: number
}

interface NativeViewportInfo {
  viewportKey: string
  width: number
  height: number
  ring: number
  pixelFormat: 'bgra' | 'rgbaf16'
  surfaceIds: number[]
}

interface NativeJournalStatus {
  exists: boolean
  recoverable: boolean
  baseRevision: number
  entryCount: number
  ignoredTruncatedTail: boolean
  error?: string | null
  divergentBackupPath?: string | null
  divergentBaseRevision?: number | null
  divergentEntryCount?: number | null
}

interface NativePlaybackInfo {
  frames: number
  width: number
  height: number
  rateNum: number
  rateDen: number
  ring: number
  pixelFormat: 'bgra' | 'rgbaf16'
  adapter: string
  surfaceIds: number[]
  scopeSurfaceIds: number[]
}

interface NativeSession {
  open(projectJson: string, media?: Record<string, string>): number
  openWithJournal(projectJson: string, journalPath: string, media?: Record<string, string>): number
  recoverJournal(journalPath: string, media?: Record<string, string>): number
  discardJournal(journalPath: string): boolean
  resetJournal?(journalPath: string): boolean
  applyCommand(commandJson: string, baseRevision?: number, media?: Record<string, string>): string
  undo(compositionId?: string): string
  redo(compositionId?: string): string
  undoDepth?(compositionId?: string): number
  redoDepth?(compositionId?: string): number
  revision(): number
  projectJson(): string
  queryExpression?(requestJson: string): string
  saveProject(destination: string, uiMetadataJson?: string, expectedBaseRevision?: number): number
  close(): void
}

interface NativePlayback {
  readonly info: NativePlaybackInfo
  readonly held: number
  readonly gpuErrors: number
  readonly releaseErrors: number
  readonly failure: string | null
  readonly reseeks: number
  readonly totalReseeks: number
  readonly gpuAllocatedMb: number
  connect(onFrame: (frame: NativeFrame) => void): void
  connectScopes(onScope: (frame: NativeScopeFrame) => void): void
  configureScopes(enabled: boolean, mode: string, intensity?: number): void
  play(from: number, request?: number): number
  stop(request?: number): number
  seek(n: number, request?: number): number
  playReverse?(from: number, speed: number, request?: number): number
  playSpan(from: number, end: number | undefined, rateNum: number, rateDen: number, repeat: number | undefined, request?: number): number
  release(slot: number, generation: number): void
  releaseScope(slot: number, generation: number): void
  close(): void
  syncFromSession?(
    session: NativeSession,
    compositionId?: string,
    media?: Record<string, string>,
  ): void
  applyPreviewPatch?(
    session: NativeSession | undefined,
    patch: string,
    revision: number,
    compositionId?: string,
    media?: Record<string, string>,
  ): void
  clearPreviewPatch?(
    session: NativeSession,
    compositionId?: string,
    media?: Record<string, string>,
  ): void
  documentSnapshot(project: string, revision: number, media?: Record<string, string>): void
  documentPatch(patch: string, revision: number, media?: Record<string, string>): void
  applyCommand?(commandJson: string, baseRevision?: number, media?: Record<string, string>): string
  undo?(compositionId?: string): string
  redo?(compositionId?: string): string
  revision?(): number
  projectJson?(): string
  saveProject?(destination: string): number
  openWithJournal?(projectJson: string, journalPath: string, media?: Record<string, string>): number
  recoverJournal?(journalPath: string, media?: Record<string, string>): number
  discardJournal?(journalPath: string): boolean
  attachViewport?(viewportKey: string, width: number, height: number, ring?: number): NativeViewportInfo
  detachViewport?(viewportKey: string): boolean
  viewports?(): NativeViewportInfo[]
  releaseViewport?(viewportKey: string, slot: number, generation: number): void
  setProxies(proxies: Record<string, string>): void
  setMonitorAudio(volume: number, muted: boolean): void
  setMixerLive(stripId: string, volumeDb?: number, pan?: number): void
  releaseMixerLive(stripId: string): void
  setCameraView?(optionsJson?: string | null): void
  setMulticamView?(specJson?: string | null): void
  startAudio(request: number, fromFrame?: number): void
  ramPreview(from: number, end: number | undefined, request?: number): number
  cacheStatus(): NativeRamCacheStatus
  clearRamCache(): void
  /** The native telemetry also says whether the clock is a reverse play's. */
  audioTelemetry(): AudioTelemetry & { readonly reverse: boolean }
}

interface NativeMediaViewerDescription {
  viewportKey: string
  mediaId: string
  path: string
  frames: number
  rateNum: number
  rateDen: number
  width: number
  height: number
  hasAudio: boolean
  renderWidth: number
  renderHeight: number
  ring: number
}

interface NativeRenderQueue {
  snapshot(): Record<string, unknown>
  enqueue(req: Record<string, unknown>): Record<string, unknown>
  remove(jobId: string): boolean
  reorder(jobId: string, newIndex: number): boolean
  moveJob(jobId: string, delta: number): boolean
  setPaused(paused: boolean): void
  cancel(jobId: string): boolean
  retry(jobId: string): boolean
  clearCompleted(): number
  clearAll(): number
  subscribe(callback: (eventJson: string) => void): void
  close(): void
}

interface NativeAudioPluginWindowHost {
  openWindow(
    stripId: string,
    slotId: string,
    pluginName: string,
    platform: string,
    handle: string,
    width?: number,
    height?: number,
    resizable?: boolean,
  ): Record<string, unknown>
  resizeWindow(stripId: string, slotId: string, width: number, height: number): Record<string, unknown>
  closeWindow(stripId: string, slotId: string): boolean
  closeAll(): number
  openCount(): number
  listWindows(): Record<string, unknown>[]
}

interface EngineAddon {
  prewarmPlayback?(): void
  gpuDeviceLost?(): boolean
  EngineSession?: new () => NativeSession
  EngineRenderQueue?: new (storePath: string) => NativeRenderQueue
  AudioPluginWindowHost?: new () => NativeAudioPluginWindowHost
  openViewportForSession?(session: NativeSession, opts: Record<string, unknown>): NativePlayback
  openProject(description: Record<string, unknown>): NativePlayback
  openMediaViewer?(description: NativeMediaViewerDescription): NativePlayback
  checkJournal?(journalPath: string): NativeJournalStatus
  recoverJournalSnapshot?(journalPath: string): string
  discardJournal?(journalPath: string): boolean
  writeProjectJsonChecked?(
    destination: string,
    projectJson: string,
    expectedBaseRevision?: number,
  ): number
  engineCounts(): { threads: number; decoders: number; leases: number }
  nativeAbort(): void
  probeMediaFile(path: string): Promise<Record<string, unknown>>
  extractThumbnailFile(
    path: string,
    atSeconds: number,
    width: number,
    height: number,
    outPath: string,
  ): Promise<string>
  extractFilmstripFiles(
    path: string,
    timestamps: number[],
    tileWidth: number,
    tileHeight: number,
    outDir: string,
  ): Promise<Array<{ timestamp: number; width: number; height: number; path: string }>>
  generateProxyFile(
    mediaId: string,
    source: string,
    outPath: string,
    maxWidth?: number,
    maxHeight?: number,
    bitRate?: number,
    gopSize?: number,
  ): Promise<{ path: string; width: number; height: number; frames: number; bytes: number; codec: string }>
  proxyProgress(mediaId: string): number
  cancelProxyGeneration(mediaId: string): void
  extractWaveformFile(
    path: string,
    samplesPerSecond?: number,
  ): Promise<{ peaks: Float32Array; duration: number; samplesPerSecond: number }>
  decodeAudioMono16k(path: string): Promise<Float32Array>
  transcribeMedia(req: {
    jobId: string
    path: string
    modelsRoot: string
    runtimePath: string
    modelId: string
    language?: string
    allowOverBudget?: boolean
  }): Promise<string>
  transcribeProgress(jobId: string): { stage: string; progress: number } | null
  transcribeCancel(jobId: string): boolean
  transcribeReservation(modelId: string, seconds: number): { neededBytes: number; budgetBytes: number }
  subtitlesParse(text: string, format: string): { start: number; end: number; text: string }[]
  subtitlesWrite(cues: { start: number; end: number; text: string }[], format: string): string
  captionsForProject(
    projectJson: string,
    transcripts: { mediaId: string; transcriptJson: string }[],
  ): { start: number; end: number; text: string }[]
  transcriptPauses(
    transcriptJson: string,
    minGap: number,
    window?: { start: number; end: number },
  ): { start: number; end: number }[]
  visionModels(modelsRoot: string): unknown[]
  visionInstallPart(modelsRoot: string, modelId: string, fileName: string): void
  visionRemoveModel(modelsRoot: string, modelId: string): boolean
  exportCapabilities(): { codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }
  builtinColorConfigs(): string[]
  describeColorConfig(config: string): Record<string, unknown>
  startExport(req: Record<string, unknown>): string
  exportProgress(jobId: string): Record<string, unknown>
  cancelExport(jobId: string): boolean
  stabilizationMethods(): unknown[]
  probeStabilization(path: string): Record<string, unknown>
  renderProjectFrame?(
    projectJson: string,
    frame: number,
    outPath: string,
    media?: Record<string, string>,
  ): { path: string; width: number; height: number; layers: number }
  collectProjectFiles?(request: {
    projectJson: string
    destinationDir: string
    mode: string
    handleFrames?: number
    mediaFiles?: Record<string, string>
    extraSidecars?: string[]
  }): Record<string, unknown>
  computeShotColorMatch?(sourceRgba: Buffer, referenceRgba: Buffer): Record<string, unknown>
  audioPluginDefaultSearchPaths?(): string[]
  scanAudioPlugins?(
    extraDirs?: string[],
    includeDefaults?: boolean,
    outOfProcess?: boolean,
  ): Record<string, unknown>
  probeAudioPlugin?(path: string, format?: string, outOfProcess?: boolean): unknown[]
  computeAudioPdc?(strips: unknown[]): Record<string, unknown>
  scanOfxPlugins?(
    extraDirs?: string[],
    includeDefaults?: boolean,
    outOfProcess?: boolean,
  ): Record<string, unknown>
  listOfxPlugins?(): unknown[]
  getOfxPluginParams?(pluginId: string, bundlePath?: string): unknown[]
  reloadOfxPlugin?(instanceId: string): Record<string, unknown>
  ofxCrashEvents?(drain?: boolean): unknown[]
  validateWasmPlugin?(
    wasmPath: string,
    register?: boolean,
    maxMemoryBytes?: number,
    maxFuelPerFrame?: number,
  ): Record<string, unknown>
  listWasmPlugins?(): unknown[]
  importAeBridgeJson?(aeBridgeJson: string, projectNameOverride?: string): Record<string, unknown>
  interchangeExport?(
    projectJson: string,
    format: string,
    options?: Record<string, unknown>,
  ): { format: string; bytes: Buffer; warnings: unknown[] }
  interchangeImport?(
    bytes: Buffer,
    format: string,
    options?: Record<string, unknown>,
  ): Record<string, unknown>
  interchangeExportFile?(
    projectJson: string,
    outPath: string,
    format?: string,
    options?: Record<string, unknown>,
  ): unknown[]
  interchangeImportFile?(
    inPath: string,
    format?: string,
    options?: Record<string, unknown>,
  ): Record<string, unknown>
  syncMulticamAudio?(requestJson: string): string
  syncMulticamTimecode?(requestJson: string): string
  multicamGridHitTest?(layout: string, nx: number, ny: number): number | null
  trackPoint?(requestJson: string): string
  trackPlanar?(requestJson: string): string
  trackMask?(requestJson: string): string
  solveCameraTrack?(requestJson: string): string
  computeGroundPlane?(requestJson: string): string
  rotoModelStatus?(modelsRoot: string): Record<string, unknown>
  rotoInstallModelPart?(modelsRoot: string, fileName: string): void
  rotoRemoveModel?(modelsRoot: string): boolean
  rotoPromptHash?(promptsJson: string): string
  rotoCapabilities?(): Record<string, unknown>
}

const addonPath = process.env.EDITOR_ENGINE_ADDON
if (!addonPath) throw new Error('EDITOR_ENGINE_ADDON is not set')

const addon = createRequire(__filename)(addonPath) as EngineAddon
const port = (process as unknown as { parentPort: Electron.ParentPort }).parentPort
if (!port) throw new Error('engine-worker must run inside an Electron utilityProcess')
addon.prewarmPlayback?.()

const DEVICE_LOST_EXIT_CODE = 75
setInterval(() => {
  if (!addon.gpuDeviceLost?.()) return
  process.stderr.write('[engine-worker] the playback device was lost (a driver reset): restarting the engine\n')
  process.exit(DEVICE_LOST_EXIT_CODE)
}, 1000).unref()

let session: NativeSession | null = null
let playback: NativePlayback | null = null
let activeCompositionId: string | null = null
let generation = 0
let connectedAt = 0
let lastCacheVersion = -1
let lastCacheActive = false
let cachePollTimer: ReturnType<typeof setInterval> | null = null
let renderQueue: NativeRenderQueue | null = null
let renderQueueStorePath: string | null = null
let audioPluginWindowHost: NativeAudioPluginWindowHost | null = null
const RENDER_QUEUE_SIDECARS_FILENAME = 'render-queue-sidecars.json'
let sidecarPersistSeq = 0

interface PendingSidecarEntry {
  path: string
  content: string
  overwrite: boolean
}

const pendingRenderQueueSidecars = new Map<string, PendingSidecarEntry>()

function sidecarManifestPathFor(storePath: string): string {
  return path.join(path.dirname(path.resolve(storePath)), RENDER_QUEUE_SIDECARS_FILENAME)
}

function loadRenderQueueSidecars(storePath: string): void {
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
          overwrite: entry.overwrite !== false,
        })
      }
    }
  } catch (err) {
    process.stderr.write(
      `[engine-worker] failed to parse sidecar manifest ${manifestPath}: ${err instanceof Error ? err.message : String(err)}\n`,
    )
  }
}

function persistRenderQueueSidecars(): void {
  if (!renderQueueStorePath) return
  const manifestPath = sidecarManifestPathFor(renderQueueStorePath)
  const tmpPath = `${manifestPath}.${process.pid}.${Date.now()}.${++sidecarPersistSeq}.tmp`
  try {
    mkdirSync(path.dirname(manifestPath), { recursive: true })
    const payload = JSON.stringify({
      version: 1,
      entries: Object.fromEntries(pendingRenderQueueSidecars),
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

function toBuffer(raw: unknown, label: string): Buffer {
  if (Buffer.isBuffer(raw)) return raw
  if (raw instanceof Uint8Array) return Buffer.from(raw.buffer, raw.byteOffset, raw.byteLength)
  if (raw instanceof ArrayBuffer) return Buffer.from(raw)
  if (ArrayBuffer.isView(raw)) return Buffer.from(raw.buffer, raw.byteOffset, raw.byteLength)
  if (Array.isArray(raw)) return Buffer.from(raw as number[])
  throw new Error(`${label} must be a byte buffer`)
}

function defaultSidecarSrtPath(outPath: string): string {
  const parsed = path.parse(outPath)
  return path.join(parsed.dir, `${parsed.name}.srt`)
}

async function writeSidecarFile(targetPath: string, content: string, overwrite: boolean): Promise<void> {
  const resolved = path.resolve(targetPath)
  await fs.mkdir(path.dirname(resolved), { recursive: true })
  let dest = resolved
  if (!overwrite) {
    const parsed = path.parse(resolved)
    let attempt = 1
    while (true) {
      try {
        await fs.access(dest)
        attempt += 1
        dest = path.join(parsed.dir, `${parsed.name} (${attempt})${parsed.ext || '.srt'}`)
      } catch {
        break
      }
    }
  }
  const tmp = `${dest}.${process.pid}.${Date.now()}.${++sidecarPersistSeq}.tmp`
  try {
    await fs.writeFile(tmp, content, 'utf8')
    await fs.rename(tmp, dest)
  } catch (err) {
    try {
      await fs.unlink(tmp)
    } catch {}
    throw err
  }
}

function flushCompletedSidecars(snapshot: Record<string, unknown>): void {
  if (pendingRenderQueueSidecars.size === 0) return
  const jobs = Array.isArray(snapshot.jobs) ? (snapshot.jobs as Array<Record<string, unknown>>) : []
  const liveJobIds = new Set<string>()
  let dirty = false
  for (const job of jobs) {
    const id = typeof job.id === 'string' ? job.id : ''
    if (!id) continue
    liveJobIds.add(id)
    const pending = pendingRenderQueueSidecars.get(id)
    if (!pending) continue
    const status = String(job.status ?? '')
    if (status === 'completed') {
      pendingRenderQueueSidecars.delete(id)
      dirty = true
      void writeSidecarFile(pending.path, pending.content, pending.overwrite).catch((err: unknown) => {
        process.stderr.write(
          `[engine-worker] failed to write sidecar SRT for job ${id}: ${err instanceof Error ? err.message : String(err)}\n`,
        )
      })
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
    persistRenderQueueSidecars()
  }
}

function emitRenderQueueSnapshot(): void {
  if (!renderQueue) return
  try {
    const snapshot = renderQueue.snapshot()
    flushCompletedSidecars(snapshot)
    port.postMessage({ type: 'renderQueueSnapshot', snapshot })
  } catch {
    // Queue may be closing during shutdown.
  }
}

function ensureRenderQueue(storePathRaw?: unknown): NativeRenderQueue {
  if (renderQueue) return renderQueue
  if (typeof addon.EngineRenderQueue !== 'function') {
    throw new Error('EngineRenderQueue is not supported by this native addon')
  }
  const candidate =
    typeof storePathRaw === 'string' && storePathRaw.trim().length > 0
      ? storePathRaw.trim()
      : renderQueueStorePath ??
        process.env.EDITOR_RENDER_QUEUE_STORE ??
        path.join(os.tmpdir(), 'video-editor-render-queue.json')
  renderQueueStorePath = candidate
  loadRenderQueueSidecars(candidate)
  const queue = new addon.EngineRenderQueue(candidate)
  flushCompletedSidecars(queue.snapshot())
  queue.subscribe(() => {
    emitRenderQueueSnapshot()
  })
  renderQueue = queue
  return queue
}

function ensureAudioPluginWindowHost(): NativeAudioPluginWindowHost {
  if (audioPluginWindowHost) return audioPluginWindowHost
  if (typeof addon.AudioPluginWindowHost !== 'function') {
    throw new Error('AudioPluginWindowHost is not supported by this native addon')
  }
  audioPluginWindowHost = new addon.AudioPluginWindowHost()
  return audioPluginWindowHost
}

function syncPlaybackWithSession(extraMedia?: Record<string, string>): void {
  if (!playback || !session || typeof playback.syncFromSession !== 'function') return
  try {
    playback.syncFromSession(session, activeCompositionId ?? undefined, extraMedia)
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err)
    if (msg.includes('size changed')) return
    if (activeCompositionId && msg.includes('is not there')) {
      activeCompositionId = null
      try {
        playback.syncFromSession(session, undefined, extraMedia)
      } catch (fallbackErr) {
        const fallbackMsg = fallbackErr instanceof Error ? fallbackErr.message : String(fallbackErr)
        if (!fallbackMsg.includes('size changed')) throw fallbackErr
      }
      return
    }
    throw err
  }
}

const absNow = () => performance.timeOrigin + performance.now()

function normalizeCacheStatus(s: NativeRamCacheStatus) {
  return {
    cachedRanges: Array.isArray(s.cachedRanges)
      ? s.cachedRanges.map((r) => ({ start: Number(r.start), end: Number(r.end) }))
      : [],
    cachedFrames: Number(s.cachedFrames ?? 0),
    budgetBytes: Number(s.budgetBytes ?? 0),
    usedBytes: Number(s.usedBytes ?? 0),
    active: Boolean(s.active),
    state: String(s.state ?? 'idle'),
    currentFrame: typeof s.currentFrame === 'number' ? s.currentFrame : null,
    rangeStart: Number(s.rangeStart ?? 0),
    rangeEnd: Number(s.rangeEnd ?? 0),
    totalFrames: Number(s.totalFrames ?? 0),
    version: Number(s.version ?? 0),
  }
}

function emptyCacheStatus() {
  return {
    cachedRanges: [] as Array<{ start: number; end: number }>,
    cachedFrames: 0,
    budgetBytes: 0,
    usedBytes: 0,
    active: false,
    state: 'idle',
    currentFrame: null as number | null,
    rangeStart: 0,
    rangeEnd: 0,
    totalFrames: playback?.info.frames ?? 0,
    version: 0,
  }
}

function emitCacheStatus(force = false): void {
  if (!playback) return
  const status = normalizeCacheStatus(playback.cacheStatus())
  if (!force && status.version === lastCacheVersion && status.active === lastCacheActive) {
    return
  }
  lastCacheVersion = status.version
  lastCacheActive = status.active
  port.postMessage({ type: 'cacheStatus', openGeneration: generation, status })
}

function stopCachePolling(): void {
  if (cachePollTimer !== null) {
    clearInterval(cachePollTimer)
    cachePollTimer = null
  }
  lastCacheVersion = -1
  lastCacheActive = false
}

function startCachePolling(): void {
  stopCachePolling()
  cachePollTimer = setInterval(() => {
    emitCacheStatus(false)
  }, 150)
}

function reportClose(p: NativePlayback, gen: number) {
  const report = {
    generation: gen,
    failure: p.failure,
    gpuErrors: p.gpuErrors,
    releaseErrors: p.releaseErrors,
    held: p.held,
  }
  p.close()
  return report
}

const VIEWER_KEYS = new Set(['source', 'trim-in', 'trim-out'])

/** A media viewer's own playback; `generation` is minted by the host, so it never repeats across worker restarts. */
interface Viewer {
  playback: NativePlayback
  generation: number
  openMs: number
  /** Open request received until the first frame was ready to send, or null before it. */
  firstFrameMs: number | null
  framesDelivered: number
}

const viewers = new Map<string, Viewer>()

/** The viewer a command names, or null when that key is closed or was reopened since (a stale command). */
function liveViewer(msg: Record<string, unknown>): Viewer | null {
  const viewer = viewers.get(String(msg.viewportKey ?? ''))
  return viewer && viewer.generation === Number(msg.viewerGeneration) ? viewer : null
}

function closeViewer(key: string) {
  const viewer = viewers.get(key)
  if (!viewer) return null
  viewers.delete(key)
  return {
    viewportKey: key,
    openMs: viewer.openMs,
    firstFrameMs: viewer.firstFrameMs,
    framesDelivered: viewer.framesDelivered,
    ...reportClose(viewer.playback, viewer.generation),
  }
}

function silentTelemetry(): AudioTelemetry & { readonly reverse: boolean } {
  return {
    samplePosition: 0,
    timeSeconds: 0,
    frame: 0,
    playing: false,
    peakL: 0,
    peakR: 0,
    rmsL: 0,
    rmsR: 0,
    underruns: 0,
    headless: false,
    strips: [],
    loudness: {},
    outputRate: 0,
    outputChannels: 0,
    reverse: false,
  }
}

port.on('message', async (event: Electron.MessageEvent) => {
  const msg = event.data as Record<string, unknown>
  const id = typeof msg.id === 'number' ? msg.id : undefined
  const reply = (payload: Record<string, unknown>) => {
    if (id !== undefined) port.postMessage({ ...payload, id })
  }
  try {
    switch (msg.type) {
      case 'open': {
        stopCachePolling()
        const openStarted = performance.now()
        const nextCompId =
          typeof msg.compositionId === 'string' && msg.compositionId.length > 0
            ? msg.compositionId
            : null
        const nextJournalPath =
          typeof msg.journalPath === 'string' && msg.journalPath.length > 0 ? msg.journalPath : null
        let closedReport = null
        if (playback) {
          closedReport = reportClose(playback, generation)
          playback = null
          port.postMessage({ type: 'cacheStatus', openGeneration: generation, status: emptyCacheStatus() })
        }
        const closedAt = performance.now()
        let p: NativePlayback
        const usedSession = Boolean(session && typeof addon.openViewportForSession === 'function')
        if (session && typeof addon.openViewportForSession === 'function') {
          p = addon.openViewportForSession(session, {
            ring: msg.ring,
            playerWidth: msg.playerWidth,
            playerHeight: msg.playerHeight,
            devicePixelRatio: msg.devicePixelRatio,
            quality: msg.quality,
            ...(typeof msg.cacheDir === 'string' ? { cacheDir: msg.cacheDir } : {}),
            ...(nextCompId ? { compositionId: nextCompId } : {}),
            media: msg.media,
            ...(msg.hdr === true ? { hdr: true } : {}),
          })
        } else {
          p = addon.openProject({
            project: msg.project,
            media: msg.media,
            ring: msg.ring,
            playerWidth: msg.playerWidth,
            playerHeight: msg.playerHeight,
            devicePixelRatio: msg.devicePixelRatio,
            quality: msg.quality,
            ...(typeof msg.cacheDir === 'string' ? { cacheDir: msg.cacheDir } : {}),
            ...(nextJournalPath ? { journalPath: nextJournalPath } : {}),
            ...(msg.hdr === true ? { hdr: true } : {}),
          })
        }
        const madeAt = performance.now()
        try {
          if (!usedSession && !nextJournalPath) {
            p.documentSnapshot(msg.project as string, msg.revision as number, msg.media as Record<string, string>)
          }
          activeCompositionId = nextCompId
          const phases = {
            closeMs: Math.round(closedAt - openStarted),
            openMs: Math.round(madeAt - closedAt),
            snapshotMs: Math.round(performance.now() - madeAt),
          }
          generation += 1
          const myGen = generation
          const info = p.info
          connectedAt = absNow()
          p.connect((frame) => {
            port.postMessage({
              type: 'frame',
              viewportKey: 'program',
              openGeneration: myGen,
              n: frame.n,
              tick: frame.tick,
              revision: frame.revision,
              request: frame.request,
              slot: frame.slot,
              generation: frame.generation,
              ready: connectedAt + frame.readyMs,
              sentAt: absNow(),
              fromCache: Boolean(frame.fromCache),
            })
          })
          p.connectScopes((frame) => {
            port.postMessage({
              type: 'scopeFrame',
              viewportKey: 'scopes',
              openGeneration: myGen,
              mode: frame.mode,
              slot: frame.slot,
              generation: frame.generation,
            })
          })
          playback = p
          reply({ type: 'opened', info, openGeneration: myGen, usedSession, closedReport, phases })
          startCachePolling()
          emitCacheStatus(true)
        } catch (err) {
          stopCachePolling()
          try {
            p.close()
          } catch {}
          throw err
        }
        break
      }
      case 'play':
        if (!playback) throw new Error('play: the engine is not open')
        playback.play(msg.frame as number, msg.request as number | undefined)
        break
      case 'playSpan':
        if (!playback) throw new Error('playSpan: the engine is not open')
        playback.playSpan(
          msg.frame as number,
          msg.end as number | undefined,
          msg.rateNum as number,
          msg.rateDen as number,
          msg.loopFrom as number | undefined,
          msg.request as number | undefined,
        )
        break
      case 'playReverse':
        if (!playback) throw new Error('playReverse: the engine is not open')
        if (typeof playback.playReverse !== 'function') {
          throw new Error('playReverse is not supported by this native addon')
        }
        playback.playReverse(Number(msg.frame), Number(msg.speed), msg.request as number | undefined)
        break
      case 'stop':
        if (!playback) throw new Error('stop: the engine is not open')
        playback.stop(msg.request as number | undefined)
        break
      case 'seek':
        if (!playback) throw new Error('seek: the engine is not open')
        playback.seek(msg.frame as number, msg.request as number | undefined)
        break
      case 'startAudio':
        playback?.startAudio(
          Number(msg.request),
          typeof msg.fromFrame === 'number' ? msg.fromFrame : undefined,
        )
        break
      case 'setCameraView': {
        const optionsJson = typeof msg.optionsJson === 'string' ? msg.optionsJson : null
        playback?.setCameraView?.(optionsJson)
        reply({ type: 'setCameraViewResult' })
        break
      }
      case 'setMulticamView': {
        const specJson = typeof msg.specJson === 'string' ? msg.specJson : null
        playback?.setMulticamView?.(specJson)
        reply({ type: 'setMulticamViewResult' })
        break
      }
      case 'ramPreview': {
        if (!playback) throw new Error('ramPreview: the engine is not open')
        const reqNum = playback.ramPreview(
          Number(msg.from ?? 0),
          typeof msg.end === 'number' ? msg.end : undefined,
          typeof msg.request === 'number' ? msg.request : undefined,
        )
        emitCacheStatus(true)
        reply({ type: 'ramPreviewResult', request: reqNum })
        break
      }
      case 'cacheStatus':
        reply({
          type: 'cacheStatusResult',
          status: playback ? normalizeCacheStatus(playback.cacheStatus()) : emptyCacheStatus(),
        })
        break
      case 'clearRamCache':
        playback?.clearRamCache()
        emitCacheStatus(true)
        reply({ type: 'clearRamCacheResult' })
        break
      case 'snapshot':
        if (!playback) throw new Error('documentSnapshot: the engine is not open')
        playback.documentSnapshot(msg.text as string, msg.revision as number, msg.media as Record<string, string> | undefined)
        break
      case 'patch':
        if (!playback) throw new Error('documentPatch: the engine is not open')
        if (session && typeof playback.applyPreviewPatch === 'function') {
          playback.applyPreviewPatch(
            session,
            msg.text as string,
            msg.revision as number,
            activeCompositionId ?? undefined,
            msg.media as Record<string, string> | undefined,
          )
        } else {
          playback.documentPatch(msg.text as string, msg.revision as number, msg.media as Record<string, string> | undefined)
        }
        break
      case 'clearPreviewPatch':
        if (typeof msg.compositionId === 'string') {
          activeCompositionId = msg.compositionId.length > 0 ? msg.compositionId : null
        }
        if (playback && session && typeof playback.clearPreviewPatch === 'function') {
          playback.clearPreviewPatch(
            session,
            activeCompositionId ?? undefined,
            msg.media as Record<string, string> | undefined,
          )
        }
        break
      case 'applyCommand': {
        const extraMedia = msg.media as Record<string, string> | undefined
        let deltaJson: string
        if (session) {
          deltaJson = session.applyCommand(
            String(msg.commandJson ?? ''),
            typeof msg.baseRevision === 'number' ? msg.baseRevision : undefined,
            extraMedia,
          )
          syncPlaybackWithSession(extraMedia)
        } else if (playback && typeof playback.applyCommand === 'function') {
          deltaJson = playback.applyCommand(
            String(msg.commandJson ?? ''),
            typeof msg.baseRevision === 'number' ? msg.baseRevision : undefined,
            extraMedia,
          )
        } else {
          throw new Error('applyCommand: the engine session is not open')
        }
        const delta = JSON.parse(deltaJson) as Record<string, unknown>
        const sessionEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : undefined
        port.postMessage({ type: 'sessionDelta', openGeneration: generation, sessionEpoch, delta })
        reply({ type: 'applyCommandResult', delta })
        break
      }
      case 'undo': {
        const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
        let deltaJson: string
        if (session) {
          deltaJson = session.undo(compId)
          syncPlaybackWithSession()
        } else if (playback && typeof playback.undo === 'function') {
          deltaJson = playback.undo(compId)
        } else {
          throw new Error('undo: the engine session is not open')
        }
        const delta = JSON.parse(deltaJson) as Record<string, unknown>
        const sessionEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : undefined
        port.postMessage({ type: 'sessionDelta', openGeneration: generation, sessionEpoch, delta })
        reply({ type: 'undoResult', delta })
        break
      }
      case 'redo': {
        const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
        let deltaJson: string
        if (session) {
          deltaJson = session.redo(compId)
          syncPlaybackWithSession()
        } else if (playback && typeof playback.redo === 'function') {
          deltaJson = playback.redo(compId)
        } else {
          throw new Error('redo: the engine session is not open')
        }
        const delta = JSON.parse(deltaJson) as Record<string, unknown>
        const sessionEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : undefined
        port.postMessage({ type: 'sessionDelta', openGeneration: generation, sessionEpoch, delta })
        reply({ type: 'redoResult', delta })
        break
      }
      case 'revision':
        reply({
          type: 'revisionResult',
          revision: session
            ? session.revision()
            : playback && typeof playback.revision === 'function'
              ? playback.revision()
              : 0,
        })
        break
      case 'projectJson': {
        if (session) {
          reply({ type: 'projectJsonResult', projectJson: session.projectJson() })
        } else if (playback && typeof playback.projectJson === 'function') {
          reply({ type: 'projectJsonResult', projectJson: playback.projectJson() })
        } else {
          throw new Error('projectJson: the engine session is not open')
        }
        break
      }
      case 'sessionSnapshot': {
        const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
        if (session) {
          reply({
            type: 'sessionSnapshotResult',
            revision: session.revision(),
            projectJson: session.projectJson(),
            undoDepth: typeof session.undoDepth === 'function' ? session.undoDepth(compId) : 0,
            redoDepth: typeof session.redoDepth === 'function' ? session.redoDepth(compId) : 0,
          })
        } else if (playback && typeof playback.projectJson === 'function') {
          reply({
            type: 'sessionSnapshotResult',
            revision: typeof playback.revision === 'function' ? playback.revision() : 0,
            projectJson: playback.projectJson(),
            undoDepth: 0,
            redoDepth: 0,
          })
        } else {
          throw new Error('sessionSnapshot: the engine session is not open')
        }
        break
      }
      case 'queryExpression': {
        if (!session || typeof session.queryExpression !== 'function') {
          throw new Error('queryExpression: the engine session is not open')
        }
        reply({ type: 'queryExpressionResult', answer: session.queryExpression(String(msg.request ?? '')) })
        break
      }
      case 'saveProject': {
        const destination = String(msg.destination ?? '')
        const uiMetadataJson =
          typeof msg.uiMetadataJson === 'string' ? msg.uiMetadataJson : undefined
        const expectedBaseRevision =
          typeof msg.expectedBaseRevision === 'number' ? msg.expectedBaseRevision : undefined
        let rev: number
        let projectJson: string | undefined
        if (session) {
          rev = session.saveProject(destination, uiMetadataJson, expectedBaseRevision)
          if (typeof session.projectJson === 'function') {
            projectJson = session.projectJson()
          }
        } else if (playback && typeof playback.saveProject === 'function') {
          rev = playback.saveProject(destination)
          if (typeof playback.projectJson === 'function') {
            projectJson = playback.projectJson()
          }
        } else {
          throw new Error('saveProject: the engine session is not open')
        }
        reply({
          type: 'saveProjectResult',
          revision: rev,
          ...(projectJson !== undefined ? { projectJson } : {}),
        })
        break
      }
      case 'openWithJournal': {
        const nextJ = String(msg.journalPath ?? '')
        const projJson = String(msg.projectJson ?? '')
        const extraMedia = msg.media as Record<string, string> | undefined
        let rev: number
        if (typeof addon.EngineSession === 'function') {
          session ??= new addon.EngineSession()
          rev = session.openWithJournal(projJson, nextJ, extraMedia)
          syncPlaybackWithSession(extraMedia)
        } else if (playback && typeof playback.openWithJournal === 'function') {
          rev = playback.openWithJournal(projJson, nextJ, extraMedia)
        } else {
          throw new Error('openWithJournal: the engine session is not open')
        }
        reply({ type: 'openWithJournalResult', revision: rev })
        break
      }
      case 'checkJournal': {
        if (typeof addon.checkJournal !== 'function') {
          throw new Error('checkJournal is not supported by this native addon')
        }
        const status = addon.checkJournal(String(msg.journalPath ?? ''))
        reply({ type: 'checkJournalResult', status })
        break
      }
      case 'recoverJournalSnapshot': {
        if (typeof addon.recoverJournalSnapshot !== 'function') {
          throw new Error('recoverJournalSnapshot is not supported by this native addon')
        }
        const projectJson = addon.recoverJournalSnapshot(String(msg.journalPath ?? ''))
        reply({ type: 'recoverJournalSnapshotResult', projectJson })
        break
      }
      case 'recoverJournal': {
        const nextJ = String(msg.journalPath ?? '')
        const extraMedia = msg.media as Record<string, string> | undefined
        let rev: number
        let projectJson = ''
        let undoDepth = 0
        let redoDepth = 0
        if (typeof addon.EngineSession === 'function') {
          session ??= new addon.EngineSession()
          rev = session.recoverJournal(nextJ, extraMedia)
          projectJson = session.projectJson()
          undoDepth = typeof session.undoDepth === 'function' ? session.undoDepth() : 0
          redoDepth = typeof session.redoDepth === 'function' ? session.redoDepth() : 0
          syncPlaybackWithSession(extraMedia)
        } else if (playback && typeof playback.recoverJournal === 'function') {
          rev = playback.recoverJournal(nextJ, extraMedia)
          if (typeof playback.projectJson === 'function') {
            projectJson = playback.projectJson()
          }
        } else {
          throw new Error('recoverJournal: the engine session is not open')
        }
        reply({ type: 'recoverJournalResult', revision: rev, projectJson, undoDepth, redoDepth })
        break
      }
      case 'discardJournal': {
        const journalPath = String(msg.journalPath ?? '')
        const removed = session
          ? session.discardJournal(journalPath)
          : playback && typeof playback.discardJournal === 'function'
            ? playback.discardJournal(journalPath)
            : typeof addon.discardJournal === 'function'
              ? addon.discardJournal(journalPath)
              : false
        reply({ type: 'discardJournalResult', removed })
        break
      }
      case 'writeProjectJsonChecked': {
        if (typeof addon.writeProjectJsonChecked !== 'function') {
          throw new Error('writeProjectJsonChecked is not supported by this native addon')
        }
        const destination = String(msg.destination ?? '')
        const projectJson = String(msg.projectJson ?? '')
        const expectedBaseRevision =
          typeof msg.expectedBaseRevision === 'number' ? msg.expectedBaseRevision : undefined
        const revision = addon.writeProjectJsonChecked(
          destination,
          projectJson,
          expectedBaseRevision,
        )
        reply({ type: 'writeProjectJsonCheckedResult', revision })
        break
      }
      case 'attachViewport': {
        if (!playback || typeof playback.attachViewport !== 'function') {
          throw new Error('attachViewport: the engine is not open')
        }
        const viewport = playback.attachViewport(
          String(msg.viewportKey ?? ''),
          Number(msg.width ?? 0),
          Number(msg.height ?? 0),
          typeof msg.ring === 'number' ? msg.ring : undefined,
        )
        reply({ type: 'attachViewportResult', viewport })
        break
      }
      case 'detachViewport': {
        if (!playback || typeof playback.detachViewport !== 'function') {
          throw new Error('detachViewport: the engine is not open')
        }
        const detached = playback.detachViewport(String(msg.viewportKey ?? ''))
        reply({ type: 'detachViewportResult', detached })
        break
      }
      case 'listViewports':
        reply({
          type: 'listViewportsResult',
          viewports: playback && typeof playback.viewports === 'function' ? playback.viewports() : [],
        })
        break
      case 'releaseViewport':
        if (playback && msg.openGeneration === generation) {
          const vk = String(msg.viewportKey ?? 'program')
          if (typeof playback.releaseViewport === 'function') {
            playback.releaseViewport(vk, Number(msg.slot), Number(msg.generation))
          } else if (vk === 'scopes') {
            playback.releaseScope(msg.slot as number, msg.generation as number)
          } else {
            playback.release(msg.slot as number, msg.generation as number)
          }
        }
        break
      case 'setProxies':
        playback?.setProxies((msg.proxies ?? {}) as Record<string, string>)
        break
      case 'setMonitorAudio':
        playback?.setMonitorAudio(Number(msg.volume ?? 1), Boolean(msg.muted))
        break
      case 'setMixerLive':
        playback?.setMixerLive(
          String(msg.stripId ?? ''),
          typeof msg.volumeDb === 'number' ? msg.volumeDb : undefined,
          typeof msg.pan === 'number' ? msg.pan : undefined,
        )
        break
      case 'releaseMixerLive':
        playback?.releaseMixerLive(String(msg.stripId ?? ''))
        break
      case 'audioTelemetry': {
        const idle: AudioTelemetry = {
          samplePosition: 0,
          timeSeconds: 0,
          frame: 0,
          playing: false,
          peakL: 0,
          peakR: 0,
          rmsL: 0,
          rmsR: 0,
          underruns: 0,
          headless: false,
          strips: [],
          loudness: {},
          outputRate: 0,
          outputChannels: 0,
        }
        reply({ type: 'audioTelemetryResult', telemetry: playback ? playback.audioTelemetry() : idle })
        break
      }
      case 'extractWaveform': {
        const waveform = await addon.extractWaveformFile(
          String(msg.path ?? ''),
          typeof msg.samplesPerSecond === 'number' ? msg.samplesPerSecond : undefined,
        )
        reply({ type: 'extractWaveformResult', waveform })
        break
      }
      case 'decodeAudioMono16k': {
        const samples = await addon.decodeAudioMono16k(String(msg.path ?? ''))
        reply({ type: 'decodeAudioMono16kResult', samples })
        break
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
        break
      }
      case 'transcribeProgress': {
        reply({ type: 'transcribeProgressResult', progress: addon.transcribeProgress(String(msg.jobId ?? '')) })
        break
      }
      case 'transcribeCancel': {
        reply({ type: 'transcribeCancelResult', cancelled: addon.transcribeCancel(String(msg.jobId ?? '')) })
        break
      }
      case 'transcribeReservation': {
        reply({
          type: 'transcribeReservationResult',
          reservation: addon.transcribeReservation(String(msg.modelId ?? ''), Number(msg.seconds ?? 0)),
        })
        break
      }
      case 'subtitlesParse': {
        reply({
          type: 'subtitlesParseResult',
          cues: addon.subtitlesParse(String(msg.text ?? ''), String(msg.format ?? '')),
        })
        break
      }
      case 'subtitlesWrite': {
        const cues = (msg.cues ?? []) as { start: number; end: number; text: string }[]
        reply({ type: 'subtitlesWriteResult', text: addon.subtitlesWrite(cues, String(msg.format ?? '')) })
        break
      }
      case 'transcriptPauses': {
        const window = msg.window as { start: number; end: number } | undefined
        reply({
          type: 'transcriptPausesResult',
          pauses: addon.transcriptPauses(String(msg.transcriptJson ?? ''), Number(msg.minGap ?? 0), window ?? undefined),
        })
        break
      }
      case 'captionsForProject': {
        const projectJson = session?.projectJson() ?? playback?.projectJson?.()
        if (projectJson === undefined) throw new Error('captionsForProject: the engine session is not open')
        const transcripts = (msg.transcripts ?? []) as { mediaId: string; transcriptJson: string }[]
        reply({ type: 'captionsForProjectResult', cues: addon.captionsForProject(projectJson, transcripts) })
        break
      }
      case 'visionModels': {
        reply({ type: 'visionModelsResult', models: addon.visionModels(String(msg.modelsRoot ?? '')) })
        break
      }
      case 'visionInstallPart': {
        addon.visionInstallPart(
          String(msg.modelsRoot ?? ''),
          String(msg.modelId ?? ''),
          String(msg.fileName ?? ''),
        )
        reply({ type: 'visionInstallPartResult' })
        break
      }
      case 'visionRemoveModel': {
        const removed = addon.visionRemoveModel(String(msg.modelsRoot ?? ''), String(msg.modelId ?? ''))
        reply({ type: 'visionRemoveModelResult', removed })
        break
      }
      case 'probeMedia': {
        const result = await addon.probeMediaFile(String(msg.path ?? ''))
        reply({ type: 'probeMediaResult', result })
        break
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
        break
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
        break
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
        break
      }
      case 'cancelProxy':
        addon.cancelProxyGeneration(String(msg.mediaId ?? ''))
        reply({ type: 'cancelledProxy' })
        break
      case 'exportCapabilities':
        reply({ type: 'exportCapabilitiesResult', capabilities: addon.exportCapabilities() })
        break
      case 'builtinColorConfigs':
        reply({ type: 'builtinColorConfigsResult', configs: addon.builtinColorConfigs() })
        break
      case 'describeColorConfig':
        reply({ type: 'describeColorConfigResult', description: addon.describeColorConfig(String(msg.config ?? '')) })
        break
      case 'startExport': {
        const jobId = addon.startExport((msg.req as Record<string, unknown>) ?? {})
        reply({ type: 'startExportResult', jobId })
        break
      }
      case 'exportProgress': {
        const progress = addon.exportProgress(String(msg.jobId ?? ''))
        reply({ type: 'exportProgressResult', progress })
        break
      }
      case 'cancelExport': {
        const cancelled = addon.cancelExport(String(msg.jobId ?? ''))
        reply({ type: 'cancelExportResult', cancelled })
        break
      }
      case 'stabilizationMethods':
        reply({ type: 'stabilizationMethodsResult', methods: addon.stabilizationMethods() })
        break
      case 'probeStabilization':
        reply({
          type: 'probeStabilizationResult',
          result: addon.probeStabilization(String(msg.path ?? '')),
        })
        break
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
        const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-project-frame-'))
        const outPath = path.join(tmpDir, 'frame.png')
        try {
          addon.renderProjectFrame(projectJson, frame, outPath, mediaFiles)
          const png = await fs.readFile(outPath)
          reply({
            type: 'renderProjectFrameResult',
            dataUri: `data:image/png;base64,${png.toString('base64')}`,
          })
        } finally {
          await fs.rm(tmpDir, { recursive: true, force: true }).catch(() => {})
        }
        break
      }
      case 'openViewer': {
        const started = performance.now()
        const key = String(msg.viewportKey ?? '')
        if (!VIEWER_KEYS.has(key)) throw new Error(`openViewer: ${key} is not a media viewer key`)
        if (typeof addon.openMediaViewer !== 'function') {
          throw new Error('openMediaViewer is not supported by this native addon')
        }
        const spec = (msg.spec ?? {}) as Record<string, unknown>
        const rate = (spec.rate ?? {}) as Record<string, unknown>
        const closedReport = closeViewer(key)
        const p = addon.openMediaViewer({
          viewportKey: key,
          mediaId: String(spec.mediaId ?? ''),
          path: String(spec.path ?? ''),
          frames: Number(spec.frames ?? 0),
          rateNum: Number(rate.num ?? 0),
          rateDen: Number(rate.den ?? 0),
          width: Number(spec.width ?? 0),
          height: Number(spec.height ?? 0),
          hasAudio: Boolean(spec.hasAudio),
          renderWidth: Number(spec.renderWidth ?? 0),
          renderHeight: Number(spec.renderHeight ?? 0),
          ring: Number(msg.ring ?? 4),
        })
        try {
          const viewer: Viewer = {
            playback: p,
            generation: Number(msg.viewerGeneration),
            openMs: 0,
            firstFrameMs: null,
            framesDelivered: 0,
          }
          const connected = absNow()
          p.connect((frame) => {
            viewer.framesDelivered += 1
            viewer.firstFrameMs ??= Math.round((performance.now() - started) * 10) / 10
            port.postMessage({
              type: 'viewerFrame',
              viewportKey: key,
              viewerGeneration: viewer.generation,
              n: frame.n,
              tick: frame.tick,
              revision: frame.revision,
              request: frame.request,
              slot: frame.slot,
              generation: frame.generation,
              ready: connected + frame.readyMs,
              sentAt: absNow(),
              fromCache: Boolean(frame.fromCache),
            })
          })
          viewer.openMs = Math.round((performance.now() - started) * 10) / 10
          viewers.set(key, viewer)
          reply({ type: 'viewerOpened', info: p.info, openMs: viewer.openMs, closedReport })
        } catch (err) {
          try {
            p.close()
          } catch {}
          throw err
        }
        break
      }
      case 'closeViewer': {
        const closedReport = closeViewer(String(msg.viewportKey ?? ''))
        reply({ type: 'viewerClosed', closedReport, counts: addon.engineCounts() })
        break
      }
      case 'viewerPlay': {
        const viewer = liveViewer(msg)
        if (!viewer) break
        const request = msg.request as number | undefined
        if (msg.end !== undefined || msg.rateNum !== undefined || msg.loopFrom !== undefined) {
          viewer.playback.playSpan(
            Number(msg.frame),
            msg.end as number | undefined,
            Number(msg.rateNum ?? 1),
            Number(msg.rateDen ?? 1),
            msg.loopFrom as number | undefined,
            request,
          )
        } else {
          viewer.playback.play(Number(msg.frame), request)
        }
        break
      }
      case 'viewerPlayReverse': {
        const viewer = liveViewer(msg)
        if (!viewer) break
        if (typeof viewer.playback.playReverse !== 'function') {
          throw new Error('playReverse is not supported by this native addon')
        }
        viewer.playback.playReverse(Number(msg.frame), Number(msg.speed), msg.request as number | undefined)
        break
      }
      case 'viewerStop':
        liveViewer(msg)?.playback.stop(msg.request as number | undefined)
        break
      case 'viewerSeek':
        liveViewer(msg)?.playback.seek(Number(msg.frame), msg.request as number | undefined)
        break
      case 'viewerWarm':
        liveViewer(msg)?.playback.ramPreview(
          Number(msg.frame ?? 0),
          typeof msg.end === 'number' ? msg.end : undefined,
          msg.request as number | undefined,
        )
        break
      case 'viewerStartAudio':
        liveViewer(msg)?.playback.startAudio(
          Number(msg.request),
          typeof msg.fromFrame === 'number' ? msg.fromFrame : undefined,
        )
        break
      case 'viewerSetMonitor':
        liveViewer(msg)?.playback.setMonitorAudio(Number(msg.volume ?? 1), Boolean(msg.muted))
        break
      case 'viewerTelemetry': {
        const viewer = liveViewer(msg)
        reply({
          type: 'viewerTelemetryResult',
          telemetry: viewer ? { ...silentTelemetry(), ...viewer.playback.audioTelemetry() } : silentTelemetry(),
        })
        break
      }
      case 'releaseViewer':
        liveViewer(msg)?.playback.release(Number(msg.slot), Number(msg.generation))
        break
      case 'release':
        if (playback && msg.openGeneration === generation) {
          playback.release(msg.slot as number, msg.generation as number)
        }
        break
      case 'configureScopes':
        playback?.configureScopes(
          Boolean(msg.enabled),
          String(msg.mode ?? 'parade'),
          typeof msg.intensity === 'number' ? msg.intensity : undefined,
        )
        break
      case 'releaseScope':
        if (playback && msg.openGeneration === generation) {
          playback.releaseScope(msg.slot as number, msg.generation as number)
        }
        break
      case 'close': {
        stopCachePolling()
        let closedReport = null
        if (playback) {
          closedReport = reportClose(playback, generation)
          playback = null
          port.postMessage({ type: 'cacheStatus', openGeneration: generation, status: emptyCacheStatus() })
        }
        const viewerReports = msg.viewers === true ? [...viewers.keys()].map(closeViewer) : []
        if (msg.viewers === true) {
          if (renderQueue) {
            try {
              renderQueue.close()
            } catch {}
            renderQueue = null
          }
          if (audioPluginWindowHost) {
            try {
              audioPluginWindowHost.closeAll()
            } catch {}
            audioPluginWindowHost = null
          }
          pendingRenderQueueSidecars.clear()
        }
        reply({ type: 'closed', closedReport, viewerReports, counts: addon.engineCounts() })
        break
      }
      case 'sessionClose': {
        if (session) {
          session.close()
          session = null
        }
        activeCompositionId = null
        reply({ type: 'sessionClosed' })
        break
      }
      case 'counts':
        reply({ type: 'counts', counts: addon.engineCounts() })
        break
      case 'diag':
        reply({
          type: 'diagResult',
          diag: {
            openGeneration: generation,
            hasPlayback: playback !== null,
            held: playback?.held ?? 0,
            ring: playback?.info.ring ?? 0,
            frames: playback?.info.frames ?? 0,
            failure: playback?.failure ?? null,
            gpuErrors: playback?.gpuErrors ?? 0,
            releaseErrors: playback?.releaseErrors ?? 0,
            reseeks: playback?.reseeks ?? 0,
            totalReseeks: playback?.totalReseeks ?? 0,
            gpuAllocatedMb: playback ? Math.round(playback.gpuAllocatedMb * 10) / 10 : 0,
            counts: addon.engineCounts(),
            audio: playback ? playback.audioTelemetry() : null,
            viewers: [...viewers].map(([viewportKey, viewer]) => ({
              viewportKey,
              generation: viewer.generation,
              openMs: viewer.openMs,
              firstFrameMs: viewer.firstFrameMs,
              framesDelivered: viewer.framesDelivered,
              held: viewer.playback.held,
              failure: viewer.playback.failure,
              gpuErrors: viewer.playback.gpuErrors,
              releaseErrors: viewer.playback.releaseErrors,
              reseeks: viewer.playback.reseeks,
            })),
          },
        })
        break
      case 'abort':
        addon.nativeAbort()
        break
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
        break
      }
      case 'renderQueueSnapshot': {
        const queue = ensureRenderQueue(msg.storePath)
        const snapshot = queue.snapshot()
        flushCompletedSidecars(snapshot)
        reply({ type: 'renderQueueSnapshotResult', snapshot })
        break
      }
      case 'renderQueueEnqueue': {
        const queue = ensureRenderQueue(msg.storePath)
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
          pendingRenderQueueSidecars.set(jobId, {
            path: sidecarPath,
            content: rawSidecarContent,
            overwrite: nativeSpec.overwrite !== false,
          })
          persistRenderQueueSidecars()
        }
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueEnqueueResult', job })
        break
      }
      case 'renderQueueRemove': {
        const queue = ensureRenderQueue(msg.storePath)
        const jobId = String(msg.jobId ?? '')
        if (pendingRenderQueueSidecars.delete(jobId)) {
          persistRenderQueueSidecars()
        }
        const removed = queue.remove(jobId)
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueRemoveResult', removed })
        break
      }
      case 'renderQueueReorder': {
        const queue = ensureRenderQueue(msg.storePath)
        const reordered = queue.reorder(String(msg.jobId ?? ''), Number(msg.newIndex ?? 0))
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueReorderResult', reordered })
        break
      }
      case 'renderQueueMoveJob': {
        const queue = ensureRenderQueue(msg.storePath)
        const moved = queue.moveJob(String(msg.jobId ?? ''), Number(msg.delta ?? 0))
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueMoveJobResult', moved })
        break
      }
      case 'renderQueueSetPaused': {
        const queue = ensureRenderQueue(msg.storePath)
        queue.setPaused(Boolean(msg.paused))
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueSetPausedResult' })
        break
      }
      case 'renderQueueCancel': {
        const queue = ensureRenderQueue(msg.storePath)
        const jobId = String(msg.jobId ?? '')
        if (pendingRenderQueueSidecars.delete(jobId)) {
          persistRenderQueueSidecars()
        }
        const cancelled = queue.cancel(jobId)
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueCancelResult', cancelled })
        break
      }
      case 'renderQueueRetry': {
        const queue = ensureRenderQueue(msg.storePath)
        const retried = queue.retry(String(msg.jobId ?? ''))
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueRetryResult', retried })
        break
      }
      case 'renderQueueClearCompleted': {
        const queue = ensureRenderQueue(msg.storePath)
        const cleared = queue.clearCompleted()
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueClearCompletedResult', cleared })
        break
      }
      case 'renderQueueClearAll': {
        const queue = ensureRenderQueue(msg.storePath)
        if (pendingRenderQueueSidecars.size > 0) {
          pendingRenderQueueSidecars.clear()
          persistRenderQueueSidecars()
        }
        const cleared = queue.clearAll()
        emitRenderQueueSnapshot()
        reply({ type: 'renderQueueClearAllResult', cleared })
        break
      }
      case 'computeShotColorMatch': {
        if (typeof addon.computeShotColorMatch !== 'function') {
          throw new Error('computeShotColorMatch is not supported by this native addon')
        }
        const sourceBuf = toBuffer(msg.sourceRgba, 'sourceRgba')
        const referenceBuf = toBuffer(msg.referenceRgba, 'referenceRgba')
        const result = addon.computeShotColorMatch(sourceBuf, referenceBuf)
        reply({ type: 'computeShotColorMatchResult', result })
        break
      }
      case 'audioPluginDefaultSearchPaths': {
        if (typeof addon.audioPluginDefaultSearchPaths !== 'function') {
          throw new Error('audioPluginDefaultSearchPaths is not supported by this native addon')
        }
        reply({ type: 'audioPluginDefaultSearchPathsResult', paths: addon.audioPluginDefaultSearchPaths() })
        break
      }
      case 'scanAudioPlugins': {
        if (typeof addon.scanAudioPlugins !== 'function') {
          throw new Error('scanAudioPlugins is not supported by this native addon')
        }
        const extraDirs = Array.isArray(msg.extraDirs) ? msg.extraDirs.map(String) : undefined
        const includeDefaults = typeof msg.includeDefaults === 'boolean' ? msg.includeDefaults : undefined
        const outOfProcess = typeof msg.outOfProcess === 'boolean' ? msg.outOfProcess : undefined
        const report = addon.scanAudioPlugins(extraDirs, includeDefaults, outOfProcess)
        reply({ type: 'scanAudioPluginsResult', report })
        break
      }
      case 'probeAudioPlugin': {
        if (typeof addon.probeAudioPlugin !== 'function') {
          throw new Error('probeAudioPlugin is not supported by this native addon')
        }
        const plugins = addon.probeAudioPlugin(
          String(msg.path ?? ''),
          typeof msg.format === 'string' ? msg.format : undefined,
          typeof msg.outOfProcess === 'boolean' ? msg.outOfProcess : undefined,
        )
        reply({ type: 'probeAudioPluginResult', plugins })
        break
      }
      case 'computeAudioPdc': {
        if (typeof addon.computeAudioPdc !== 'function') {
          throw new Error('computeAudioPdc is not supported by this native addon')
        }
        const plan = addon.computeAudioPdc(Array.isArray(msg.strips) ? msg.strips : [])
        reply({ type: 'computeAudioPdcResult', plan })
        break
      }
      case 'audioPluginOpenWindow': {
        const hostWin = ensureAudioPluginWindowHost()
        const record = hostWin.openWindow(
          String(msg.stripId ?? ''),
          String(msg.slotId ?? ''),
          String(msg.pluginName ?? ''),
          String(msg.platform ?? ''),
          String(msg.handle ?? ''),
          typeof msg.width === 'number' ? msg.width : undefined,
          typeof msg.height === 'number' ? msg.height : undefined,
          typeof msg.resizable === 'boolean' ? msg.resizable : undefined,
        )
        reply({ type: 'audioPluginOpenWindowResult', record })
        break
      }
      case 'audioPluginResizeWindow': {
        const hostWin = ensureAudioPluginWindowHost()
        const record = hostWin.resizeWindow(
          String(msg.stripId ?? ''),
          String(msg.slotId ?? ''),
          Number(msg.width ?? 0),
          Number(msg.height ?? 0),
        )
        reply({ type: 'audioPluginResizeWindowResult', record })
        break
      }
      case 'audioPluginCloseWindow': {
        const closed = audioPluginWindowHost
          ? audioPluginWindowHost.closeWindow(String(msg.stripId ?? ''), String(msg.slotId ?? ''))
          : false
        reply({ type: 'audioPluginCloseWindowResult', closed })
        break
      }
      case 'audioPluginListWindows': {
        const windows = audioPluginWindowHost ? audioPluginWindowHost.listWindows() : []
        reply({ type: 'audioPluginListWindowsResult', windows })
        break
      }
      case 'scanOfxPlugins': {
        if (typeof addon.scanOfxPlugins !== 'function') {
          throw new Error('scanOfxPlugins is not supported by this native addon')
        }
        const extraDirs = Array.isArray(msg.extraDirs) ? msg.extraDirs.map(String) : undefined
        const includeDefaults = typeof msg.includeDefaults === 'boolean' ? msg.includeDefaults : undefined
        const outOfProcess = typeof msg.outOfProcess === 'boolean' ? msg.outOfProcess : undefined
        const report = addon.scanOfxPlugins(extraDirs, includeDefaults, outOfProcess)
        reply({ type: 'scanOfxPluginsResult', report })
        break
      }
      case 'listOfxPlugins': {
        if (typeof addon.listOfxPlugins !== 'function') {
          throw new Error('listOfxPlugins is not supported by this native addon')
        }
        reply({ type: 'listOfxPluginsResult', plugins: addon.listOfxPlugins() })
        break
      }
      case 'getOfxPluginParams': {
        if (typeof addon.getOfxPluginParams !== 'function') {
          throw new Error('getOfxPluginParams is not supported by this native addon')
        }
        const params = addon.getOfxPluginParams(
          String(msg.pluginId ?? ''),
          typeof msg.bundlePath === 'string' ? msg.bundlePath : undefined,
        )
        reply({ type: 'getOfxPluginParamsResult', params })
        break
      }
      case 'reloadOfxPlugin': {
        if (typeof addon.reloadOfxPlugin !== 'function') {
          throw new Error('reloadOfxPlugin is not supported by this native addon')
        }
        reply({ type: 'reloadOfxPluginResult', result: addon.reloadOfxPlugin(String(msg.instanceId ?? '')) })
        break
      }
      case 'ofxCrashEvents': {
        if (typeof addon.ofxCrashEvents !== 'function') {
          throw new Error('ofxCrashEvents is not supported by this native addon')
        }
        const events = addon.ofxCrashEvents(typeof msg.drain === 'boolean' ? msg.drain : undefined)
        reply({ type: 'ofxCrashEventsResult', events })
        break
      }
      case 'validateWasmPlugin': {
        if (typeof addon.validateWasmPlugin !== 'function') {
          throw new Error('validateWasmPlugin is not supported by this native addon')
        }
        const plugin = addon.validateWasmPlugin(
          String(msg.wasmPath ?? ''),
          typeof msg.register === 'boolean' ? msg.register : undefined,
          typeof msg.maxMemoryBytes === 'number' ? msg.maxMemoryBytes : undefined,
          typeof msg.maxFuelPerFrame === 'number' ? msg.maxFuelPerFrame : undefined,
        )
        reply({ type: 'validateWasmPluginResult', plugin })
        break
      }
      case 'listWasmPlugins': {
        if (typeof addon.listWasmPlugins !== 'function') {
          throw new Error('listWasmPlugins is not supported by this native addon')
        }
        reply({ type: 'listWasmPluginsResult', plugins: addon.listWasmPlugins() })
        break
      }
      case 'importAeBridgeJson': {
        if (typeof addon.importAeBridgeJson !== 'function') {
          throw new Error('importAeBridgeJson is not supported by this native addon')
        }
        const result = addon.importAeBridgeJson(
          String(msg.aeBridgeJson ?? ''),
          typeof msg.projectNameOverride === 'string' ? msg.projectNameOverride : undefined,
        )
        reply({ type: 'importAeBridgeJsonResult', result })
        break
      }
      case 'interchangeExport': {
        if (typeof addon.interchangeExport !== 'function') {
          throw new Error('interchangeExport is not supported by this native addon')
        }
        const opts =
          msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
        const res = addon.interchangeExport(String(msg.projectJson ?? ''), String(msg.format ?? ''), opts)
        reply({
          type: 'interchangeExportResult',
          result: {
            format: res.format,
            bytes: new Uint8Array(res.bytes.buffer, res.bytes.byteOffset, res.bytes.byteLength),
            warnings: res.warnings,
          },
        })
        break
      }
      case 'interchangeImport': {
        if (typeof addon.interchangeImport !== 'function') {
          throw new Error('interchangeImport is not supported by this native addon')
        }
        const opts =
          msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
        const bytesBuf = toBuffer(msg.bytes, 'bytes')
        const result = addon.interchangeImport(bytesBuf, String(msg.format ?? ''), opts)
        reply({ type: 'interchangeImportResult', result })
        break
      }
      case 'interchangeExportFile': {
        if (typeof addon.interchangeExportFile !== 'function') {
          throw new Error('interchangeExportFile is not supported by this native addon')
        }
        const opts =
          msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
        const warnings = addon.interchangeExportFile(
          String(msg.projectJson ?? ''),
          String(msg.outPath ?? ''),
          typeof msg.format === 'string' ? msg.format : undefined,
          opts,
        )
        reply({ type: 'interchangeExportFileResult', warnings })
        break
      }
      case 'interchangeImportFile': {
        if (typeof addon.interchangeImportFile !== 'function') {
          throw new Error('interchangeImportFile is not supported by this native addon')
        }
        const opts =
          msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
        const result = addon.interchangeImportFile(
          String(msg.inPath ?? ''),
          typeof msg.format === 'string' ? msg.format : undefined,
          opts,
        )
        reply({ type: 'interchangeImportFileResult', result })
        break
      }
      case 'syncMulticamAudio': {
        if (typeof addon.syncMulticamAudio !== 'function') {
          throw new Error('syncMulticamAudio is not supported by this native addon')
        }
        const resultJson = addon.syncMulticamAudio(String(msg.requestJson ?? ''))
        reply({ type: 'syncMulticamAudioResult', result: JSON.parse(resultJson) })
        break
      }
      case 'syncMulticamTimecode': {
        if (typeof addon.syncMulticamTimecode !== 'function') {
          throw new Error('syncMulticamTimecode is not supported by this native addon')
        }
        const resultJson = addon.syncMulticamTimecode(String(msg.requestJson ?? ''))
        reply({ type: 'syncMulticamTimecodeResult', result: JSON.parse(resultJson) })
        break
      }
      case 'multicamGridHitTest': {
        if (typeof addon.multicamGridHitTest !== 'function') {
          throw new Error('multicamGridHitTest is not supported by this native addon')
        }
        const angle = addon.multicamGridHitTest(
          String(msg.layout ?? ''),
          Number(msg.nx ?? 0),
          Number(msg.ny ?? 0),
        )
        reply({ type: 'multicamGridHitTestResult', angle: typeof angle === 'number' ? angle : null })
        break
      }
      case 'trackPoint': {
        if (typeof addon.trackPoint !== 'function') {
          throw new Error('trackPoint is not supported by this native addon')
        }
        const curveJson = addon.trackPoint(String(msg.requestJson ?? ''))
        reply({ type: 'trackPointResult', curve: JSON.parse(curveJson) })
        break
      }
      case 'trackPlanar': {
        if (typeof addon.trackPlanar !== 'function') {
          throw new Error('trackPlanar is not supported by this native addon')
        }
        const curveJson = addon.trackPlanar(String(msg.requestJson ?? ''))
        reply({ type: 'trackPlanarResult', curve: JSON.parse(curveJson) })
        break
      }
      case 'trackMask': {
        if (typeof addon.trackMask !== 'function') {
          throw new Error('trackMask is not supported by this native addon')
        }
        const curveJson = addon.trackMask(String(msg.requestJson ?? ''))
        reply({ type: 'trackMaskResult', curve: JSON.parse(curveJson) })
        break
      }
      case 'solveCameraTrack': {
        if (typeof addon.solveCameraTrack !== 'function') {
          throw new Error('solveCameraTrack is not supported by this native addon')
        }
        const solveJson = addon.solveCameraTrack(String(msg.requestJson ?? ''))
        reply({ type: 'solveCameraTrackResult', result: JSON.parse(solveJson) })
        break
      }
      case 'computeGroundPlane': {
        if (typeof addon.computeGroundPlane !== 'function') {
          throw new Error('computeGroundPlane is not supported by this native addon')
        }
        const fitJson = addon.computeGroundPlane(String(msg.requestJson ?? ''))
        reply({ type: 'computeGroundPlaneResult', result: JSON.parse(fitJson) })
        break
      }
      case 'rotoModelStatus': {
        if (typeof addon.rotoModelStatus !== 'function') {
          throw new Error('rotoModelStatus is not supported by this native addon')
        }
        reply({ type: 'rotoModelStatusResult', status: addon.rotoModelStatus(String(msg.modelsRoot ?? '')) })
        break
      }
      case 'rotoInstallModelPart': {
        if (typeof addon.rotoInstallModelPart !== 'function') {
          throw new Error('rotoInstallModelPart is not supported by this native addon')
        }
        addon.rotoInstallModelPart(String(msg.modelsRoot ?? ''), String(msg.fileName ?? ''))
        reply({ type: 'rotoInstallModelPartResult' })
        break
      }
      case 'rotoRemoveModel': {
        if (typeof addon.rotoRemoveModel !== 'function') {
          throw new Error('rotoRemoveModel is not supported by this native addon')
        }
        const removed = addon.rotoRemoveModel(String(msg.modelsRoot ?? ''))
        reply({ type: 'rotoRemoveModelResult', removed })
        break
      }
      case 'rotoPromptHash': {
        if (typeof addon.rotoPromptHash !== 'function') {
          throw new Error('rotoPromptHash is not supported by this native addon')
        }
        reply({ type: 'rotoPromptHashResult', hash: addon.rotoPromptHash(String(msg.promptsJson ?? '')) })
        break
      }
      case 'rotoCapabilities': {
        if (typeof addon.rotoCapabilities !== 'function') {
          throw new Error('rotoCapabilities is not supported by this native addon')
        }
        reply({ type: 'rotoCapabilitiesResult', capabilities: addon.rotoCapabilities() })
        break
      }
      default:
        throw new Error(`unknown engine worker message: ${String(msg.type)}`)
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    if (id !== undefined) port.postMessage({ type: 'error', id, message })
    else port.postMessage({ type: 'commandError', what: String(msg.type), message })
  }
})

port.postMessage({ type: 'ready', pid: process.pid })
