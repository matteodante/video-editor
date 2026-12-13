import { utilityProcess, type UtilityProcess, type WebFrameMain } from 'electron'
import {
  EMPTY_AUDIO_TELEMETRY,
  EngineRefusalError,
  isViewportKey,
  TransportTimeoutError,
  WorkerExitedError,
  type AeBridgeImportResult,
  type AudioPluginDescriptor,
  type AudioPluginProbeOptions,
  type AudioPluginScanOptions,
  type AudioPluginScanReport,
  type AudioTelemetry,
  type CameraSolveResult,
  type CameraViewOptions,
  type ColorConfigDescription,
  type ComputeGroundPlaneRequest,
  type EditorCommand,
  type GroundPlaneAlignment,
  type GroundPlaneFit,
  type InterchangeExportResult,
  type InterchangeImportResult,
  type InterchangeOptionsInfo,
  type InterchangeWarningInfo,
  type JournalStatus,
  type MaskTrackCurve,
  type MediaViewerInfo,
  type MediaViewerKey,
  type MediaViewerSpec,
  type MediaViewerTelemetry,
  type MulticamSyncResult,
  type MulticamViewSpec,
  type NativeRenderQueueJob,
  type NativeRenderQueueJobSpec,
  type NativeRenderQueueSnapshot,
  type OfxCrashEventInfo,
  type OfxParamDescriptorInfo,
  type OfxPluginDescriptorInfo,
  type OfxReloadResult,
  type OfxScanOptions,
  type OfxScanReportInfo,
  type PdcPlan,
  type PdcStripInput,
  type PlanarTrackCurve,
  type PlayOptions,
  type PointTrackCurve,
  type RamCacheStatus,
  type RotoCapabilities,
  type RotoModelStatus,
  type SessionDelta,
  type SessionRecoveredEvent,
  type SessionSnapshot,
  type ShotColorMatchResult,
  type SolveCameraTrackRequest,
  type SyncMulticamAudioRequest,
  type SyncMulticamTimecodeRequest,
  type TrackMaskRequest,
  type TrackPlanarRequest,
  type TrackPointRequest,
  type TwoPointTrackCurve,
  type ViewportAttachment,
  type ViewportKey,
  type WasmPluginDescriptorInfo,
  type WasmValidateOptions,
} from '@editor/host-bridge'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { isMediaViewerKey } from './channels'
import { sendEngineFrame } from './frames'

const WINDOWS_RUNTIME_DLLS = ['avcodec-63.dll', 'dxcompiler.dll'] as const

/**
 * Ensures the packaged Windows runtime directories (`Video Editor/` and `resources/app/bin/`)
 * containing vendored FFmpeg and DXC DLLs are prepended to `PATH` before `dlopen` loads `addonPath`.
 * Windows `LoadLibraryExW(..., LOAD_WITH_ALTERED_SEARCH_PATH)` otherwise ignores the `.exe` folder.
 */
export function ensureWindowsAddonRuntimeEnv(
  addonPath: string,
  options?: {
    execPath?: string
    env?: NodeJS.ProcessEnv
    platform?: NodeJS.Platform
    existsSync?: (p: string) => boolean
  },
): void {
  const platform = options?.platform ?? process.platform
  if (platform !== 'win32') return

  const pathApi = path.win32
  const env = options?.env ?? process.env
  const fileExists = options?.existsSync ?? fs.existsSync
  const execDir = pathApi.dirname(options?.execPath ?? process.execPath)
  const addonDir = pathApi.dirname(addonPath)
  const addonBinDir = pathApi.resolve(addonDir, '../bin')
  const candidates = [env.EDITOR_FFMPEG_LIBDIR, execDir, addonBinDir, addonDir].filter(
    (dir): dir is string => Boolean(dir && dir.trim().length > 0),
  )

  const seen = new Set<string>()
  const runtimeDirs: string[] = []
  for (const dir of candidates) {
    const key = dir.toLowerCase()
    if (seen.has(key)) continue
    seen.add(key)
    const hasRuntimeDll = WINDOWS_RUNTIME_DLLS.some((dll) => fileExists(pathApi.join(dir, dll)))
    if (hasRuntimeDll) {
      runtimeDirs.push(dir)
    }
  }
  if (runtimeDirs.length === 0) return

  const pathKey =
    Object.keys(env).find((key) => key.toUpperCase() === 'PATH') ?? 'PATH'
  const currentEntries = (env[pathKey] ?? '')
    .split(';')
    .map((entry) => entry.trim())
    .filter(Boolean)
  const currentSet = new Set(currentEntries.map((entry) => entry.toLowerCase()))
  const missing = runtimeDirs.filter((dir) => !currentSet.has(dir.toLowerCase()))
  if (missing.length > 0) {
    env[pathKey] = [...missing, ...currentEntries].join(';')
  }

  if (!env.EDITOR_FFMPEG_LIBDIR) {
    const ffmpegDir = runtimeDirs.find((dir) => fileExists(pathApi.join(dir, 'avcodec-63.dll')))
    if (ffmpegDir) env.EDITOR_FFMPEG_LIBDIR = ffmpegDir
  }
  if (!env.EDITOR_DXC_DLL) {
    const dxcDir = runtimeDirs.find((dir) => fileExists(pathApi.join(dir, 'dxcompiler.dll')))
    if (dxcDir) env.EDITOR_DXC_DLL = pathApi.join(dxcDir, 'dxcompiler.dll')
  }
}

const PLUGIN_WORKER_BINS = [
  { envVar: 'EDITOR_AUDIO_WORKER_BIN', binName: 'editor-audio-worker' },
  { envVar: 'EDITOR_OFX_WORKER_BIN', binName: 'editor-ofx-worker' },
] as const

/**
 * Resolves packaged (`resources/app/bin/`, `resources/bin/`, adjacent `bin/`) and development
 * (`CARGO_TARGET_DIR`, ancestor `target/{release,debug}`) paths for out-of-process Rust plugin
 * workers (`editor-audio-worker`, `editor-ofx-worker`) so Electron `utilityProcess` children
 * always pass `EDITOR_AUDIO_WORKER_BIN` and `EDITOR_OFX_WORKER_BIN`.
 */
export function resolvePluginWorkerBinEnv(
  addonPath: string,
  options?: {
    execPath?: string
    resourcesPath?: string
    env?: NodeJS.ProcessEnv
    platform?: NodeJS.Platform
    existsSync?: (p: string) => boolean
  },
): Record<string, string> {
  const platform = options?.platform ?? process.platform
  const pathApi = platform === 'win32' ? path.win32 : path.posix
  const suffix = platform === 'win32' ? '.exe' : ''
  const env = options?.env ?? process.env
  const fileExists = options?.existsSync ?? fs.existsSync
  const execDir = pathApi.dirname(options?.execPath ?? process.execPath)
  const addonDir = pathApi.dirname(addonPath)
  const resourcesPath =
    options?.resourcesPath ??
    (typeof (process as NodeJS.Process & { resourcesPath?: string }).resourcesPath === 'string'
      ? (process as NodeJS.Process & { resourcesPath?: string }).resourcesPath
      : undefined)

  const resolved: Record<string, string> = {}
  for (const { envVar, binName } of PLUGIN_WORKER_BINS) {
    const existing = env[envVar]?.trim()
    if (existing && fileExists(existing)) {
      resolved[envVar] = existing
      continue
    }
    const fileName = `${binName}${suffix}`
    const candidates: string[] = []
    if (resourcesPath) {
      candidates.push(pathApi.join(resourcesPath, 'app', 'bin', fileName))
      candidates.push(pathApi.join(resourcesPath, 'bin', fileName))
    }
    candidates.push(
      pathApi.join(addonDir, 'bin', fileName),
      pathApi.resolve(addonDir, '../bin', fileName),
      pathApi.join(addonDir, fileName),
      pathApi.join(execDir, fileName),
    )
    const cargoTarget = env.CARGO_TARGET_DIR?.trim()
    if (cargoTarget) {
      candidates.push(
        pathApi.join(cargoTarget, 'release', fileName),
        pathApi.join(cargoTarget, 'debug', fileName),
      )
    }
    let cursor = addonDir
    for (let depth = 0; depth < 6; depth += 1) {
      candidates.push(
        pathApi.join(cursor, 'target', 'release', fileName),
        pathApi.join(cursor, 'target', 'debug', fileName),
        pathApi.join(cursor, 'video-editor', 'target', 'release', fileName),
        pathApi.join(cursor, 'video-editor', 'target', 'debug', fileName),
      )
      const parent = pathApi.dirname(cursor)
      if (parent === cursor) break
      cursor = parent
    }

    const found = candidates.find((cand) => fileExists(cand))
    if (found) {
      resolved[envVar] = found
    }
  }
  return resolved
}

export interface EngineOpenParams {
  project: string
  revision: number
  media: Record<string, string>
  ring: number
  playerWidth: number
  playerHeight: number
  devicePixelRatio: number
  quality?: number
  cacheDir?: string
  journalPath?: string
  compositionId?: string | null
  /** An extended-range (`rgbaf16`) ring for the HDR view; kept here so crash recovery reopens it. */
  hdr?: boolean
}

export interface EnginePlaybackInfo {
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

export interface EngineClosedReport {
  generation: number
  failure: string | null
  gpuErrors: number
  releaseErrors: number
  held: number
}

export interface EngineCounts {
  threads: number
  decoders: number
  leases: number
}

export interface EngineFrameTiming {
  n: number
  request: number
  revision: number
  at: number
  ready: number
  ipcHopMs: number
}

export interface EngineHostOptions {
  workerScript: string
  addonPath: string
  getTargetFrame: () => WebFrameMain | null
  onFrameDelivered?: (timing: EngineFrameTiming) => void
  onCommandError?: (what: string, message: string) => void
  onSendError?: () => void
  onClosedReport?: (report: EngineClosedReport) => void
  onCrash?: (info: { pid: number; exitCode: number }) => void
  onRecovered?: (info: { pid: number; recoveryMs: number }) => void
  onProxyProgress?: (mediaId: string, progress: number) => void
  onCacheStatus?: (status: RamCacheStatus) => void
  onSessionDelta?: (delta: SessionDelta) => void
  onSessionRecovered?: (event: SessionRecoveredEvent) => void
  onRenderQueueSnapshot?: (snapshot: NativeRenderQueueSnapshot) => void
  /** Persistent JSON store file path for the native Rust `EngineRenderQueue`. */
  renderQueueStorePath?: string
  onDiag?: (
    source: 'engine' | 'worker' | 'rust',
    event: string,
    data?: Record<string, unknown>,
    level?: 'info' | 'warn' | 'error',
  ) => void
  maxRestarts?: number
  restartBackoffMs?: number
  startupTimeoutMs?: number
  /** Timeout for opening a media viewer before reaping any late worker handle (default 30_000 ms). */
  viewerOpenTimeoutMs?: number
  /** Presenter slots per media viewer (default 4). */
  viewerRing?: number
  /** Frames a media viewer's presenter queues before it starts a play (default 2, never above the ring). */
  viewerPreroll?: number
}

interface NativeSurfaceTable {
  handleFor(slot: number): Buffer
  clear(): void
}

interface MainAddon {
  SurfaceTable: new (surfaceIds: number[], ownerPid?: number) => NativeSurfaceTable
}

interface SnapshotRecord {
  text: string
  revision: number
  media?: Record<string, string>
}

interface PatchRecord {
  text: string
  revision: number
  media?: Record<string, string>
}

interface PendingOpenEntry {
  params: EngineOpenParams
  snapshot: SnapshotRecord
  patches: PatchRecord[]
  waiters: Array<{
    resolve: (info: EnginePlaybackInfo) => void
    reject: (err: Error) => void
  }>
}

/**
 * What the main process keeps for one open media viewer. The spec, position and request numbers outlive a worker
 * crash so recovery can reopen the viewer where it was; the surfaces and the generation do not.
 */
interface ViewerRecord {
  spec: MediaViewerSpec
  /** Host-minted generation of the native playback drawing for this key, 0 while none is (the worker died). */
  generation: number
  table: NativeSurfaceTable | null
  info: MediaViewerInfo | null
  pixelFormat: 'bgra' | 'rgbaf16'
  /** Highest request whose frames are shown; an older request's frames are dropped. A warm never raises it. */
  shownRequest: number
  /** Highest request sent, warm included: a reopened playback resumes under it. */
  lastRequest: number
  position: number
  monitor: { volume: number; muted: boolean } | null
  framesDelivered: number
  framesTotal: number
  framesDroppedStale: number
  framesDroppedStaleGen: number
}

function silentViewerTelemetry(): MediaViewerTelemetry {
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

const absNow = () => performance.timeOrigin + performance.now()
const DEFAULT_STARTUP_TIMEOUT_MS = 15_000
const DEFAULT_VIEWER_OPEN_TIMEOUT_MS = 30_000
const DEFAULT_VIEWER_RING = 4
const DEFAULT_VIEWER_PREROLL = 2
const STABLE_WORKER_MS = 10_000

/** One downloadable local-inference model, as the engine's model store reports it. */
export interface SubtitleCueInfo {
  readonly start: number
  readonly end: number
  readonly text: string
}

export interface VisionModelInfo {
  readonly id: string
  readonly label: string
  readonly licence: string
  readonly installed: boolean
  readonly missing: readonly string[]
  readonly downloadBytes: number
  readonly installedBytes: number
  readonly path: string
  readonly files: ReadonlyArray<{
    readonly name: string
    readonly url: string
    readonly sha256: string
    readonly bytes: number
  }>
}

export class EngineHost {
  private readonly options: EngineHostOptions
  private readonly SurfaceTableCtor: MainAddon['SurfaceTable']
  private child: UtilityProcess | null = null
  private workerEpoch = 0
  private childPid = 0
  private readyPromise: Promise<void> | null = null
  private workerReady = false
  private abortStartup: ((err: Error) => void) | null = null
  private nextId = 1
  private pending = new Map<number, { resolve: (value: Record<string, unknown>) => void; reject: (error: Error) => void }>()
  private viewportTables = new Map<ViewportKey, { table: NativeSurfaceTable; attachment: ViewportAttachment }>()
  private activeOpenGeneration = 0
  private activeInfo: EnginePlaybackInfo | null = null
  private lastOpen: EngineOpenParams | null = null
  private lastSnapshot: SnapshotRecord | null = null
  private snapshotVersion = 0
  private patchesSinceSnapshot: PatchRecord[] = []
  private openInFlight = false
  private openLoopPromise: Promise<void> | null = null
  private openCalls = 0
  private pendingOpen: PendingOpenEntry | null = null
  private lastScopeConfig: { enabled: boolean; mode: string; intensity?: number } | null = null
  private lastMonitor: { volume: number; muted: boolean } | null = null
  private lastCameraView: CameraViewOptions | null = null
  private lastMulticamView: MulticamViewSpec | null = null
  private lastSeekFrame = 0
  private lastRequest = 0
  private shuttingDown = false
  private recovering: Promise<void> | null = null
  /** The viewers' reopen after the last recovery; nothing but `waitRecovery` waits for it. */
  private reopeningViewers: Promise<void> | null = null
  private cancelBackoff: (() => void) | null = null
  private consecutiveCrashes = 0
  private workerReadyAt = 0
  private lastProxies: Record<string, string> = {}
  private sessionEpoch = 0
  private activeSession: {
    journalPath: string
    projectJson: string
    savedProjectPath?: string
    media?: Record<string, string>
  } | null = null
  private inFlightSlots = new Map<
    string,
    { openGen: number; slot: number; generation: number; n: number; request: number; sentAt: number; release: () => void }
  >()
  private scopeSlotsOut = new Map<string, () => void>()
  private framesDelivered = 0
  private framesDroppedStaleReq = 0
  private framesDroppedStaleGen = 0
  private framesDroppedNoTarget = 0
  private framesSendErrors = 0
  private lastFrameN: number | null = null
  private lastFrameRequest: number | null = null
  private lastFrameRevision: number | null = null
  private lastFrameAt: number | null = null
  private viewers = new Map<MediaViewerKey, ViewerRecord>()
  private viewerOps = new Map<MediaViewerKey, Promise<void>>()
  private pendingViewerGenerations = new Map<MediaViewerKey, number>()
  private viewerGeneration = 0
  private viewerSlotsOut = new Map<string, { viewportKey: MediaViewerKey; release: () => void }>()

  constructor(options: EngineHostOptions) {
    this.options = options
    ensureWindowsAddonRuntimeEnv(options.addonPath)
    const callerRef = typeof __filename === 'string' ? __filename : import.meta.url
    const addon = createRequire(callerRef)(options.addonPath) as MainAddon
    this.SurfaceTableCtor = addon.SurfaceTable
  }

  get pid(): number {
    return this.childPid
  }

  start(): void {
    this.spawn().catch((err: unknown) => {
      if (this.shuttingDown) return
      this.options.onCommandError?.('start', err instanceof Error ? err.message : String(err))
    })
  }

  private async spawn(fromRecovery = false): Promise<void> {
    if (this.shuttingDown) {
      throw new WorkerExitedError('EngineHost is shutting down')
    }
    if (!fromRecovery && this.recovering) {
      await this.recovering
      if (this.shuttingDown) {
        throw new WorkerExitedError('EngineHost is shutting down')
      }
    }
    if (this.readyPromise && this.child) return this.readyPromise

    const startupTimeoutMs = Math.max(1, this.options.startupTimeoutMs ?? DEFAULT_STARTUP_TIMEOUT_MS)
    const workerBins = resolvePluginWorkerBinEnv(this.options.addonPath)
    const child = utilityProcess.fork(this.options.workerScript, [], {
      env: {
        ...process.env,
        ...workerBins,
        EDITOR_ENGINE_ADDON: this.options.addonPath,
        ...(this.options.renderQueueStorePath
          ? { EDITOR_RENDER_QUEUE_STORE: this.options.renderQueueStorePath }
          : {}),
      },
      stdio: 'pipe',
    })
    let stderrBuf = ''
    const emitStderrLine = (rawLine: string) => {
      const line = rawLine.trim()
      if (!line) return
      console.error(`[engine-worker] ${line}`)
      const src = line.startsWith('[rust-diag]') ? 'rust' : 'worker'
      const lower = line.toLowerCase()
      const level = lower.includes('fail') || lower.includes('err') || lower.includes('panic') ? 'error' : 'warn'
      this.options.onDiag?.(src, 'stderr', { line }, level)
    }
    child.stderr?.on('data', (chunk: Buffer) => {
      stderrBuf += chunk.toString('utf8')
      const lines = stderrBuf.split('\n')
      stderrBuf = lines.pop() ?? ''
      for (const line of lines) emitStderrLine(line)
    })
    this.child = child
    this.workerEpoch += 1
    this.workerReady = false
    this.readyPromise = new Promise<void>((resolve, reject) => {
      let settled = false
      let ready = false
      let startupTimer: ReturnType<typeof setTimeout> | null = null
      const clearStartup = () => {
        if (startupTimer !== null) {
          clearTimeout(startupTimer)
          startupTimer = null
        }
        if (this.abortStartup === failStartup) {
          this.abortStartup = null
        }
      }
      const failStartup = (err: Error) => {
        if (settled) return
        settled = true
        clearStartup()
        if (this.child === child) {
          this.child = null
          this.childPid = 0
          this.readyPromise = null
          this.workerReady = false
          this.activeOpenGeneration = 0
          this.activeInfo = null
        }
        try {
          child.kill()
        } catch {}
        reject(err)
      }
      this.abortStartup = failStartup
      startupTimer = setTimeout(() => {
        failStartup(
          new TransportTimeoutError(`engine worker timed out starting up after ${startupTimeoutMs}ms`, {
            operation: 'startup',
            timeoutMs: startupTimeoutMs,
          }),
        )
      }, startupTimeoutMs)

      child.on('message', (raw: unknown) => {
        if (this.child !== child) return
        const msg = raw as Record<string, unknown>
        if (msg.type === 'ready') {
          if (settled) return
          settled = true
          ready = true
          clearStartup()
          this.workerReady = true
          this.workerReadyAt = absNow()
          this.childPid = Number(msg.pid ?? 0)
          this.options.onDiag?.('worker', 'worker.ready', { pid: this.childPid })
          resolve()
          return
        }
        if (msg.type === 'frame') {
          if (absNow() - this.workerReadyAt >= STABLE_WORKER_MS) this.consecutiveCrashes = 0
          this.handleFrame(msg)
          return
        }
        if (msg.type === 'scopeFrame') {
          this.handleScopeFrame(msg)
          return
        }
        if (msg.type === 'viewerFrame') {
          this.handleViewerFrame(msg)
          return
        }
        if (msg.type === 'proxyProgress') {
          this.options.onProxyProgress?.(String(msg.mediaId ?? ''), Number(msg.progress ?? 0))
          return
        }
        if (msg.type === 'cacheStatus') {
          if (Number(msg.openGeneration) === this.activeOpenGeneration && msg.status) {
            this.options.onCacheStatus?.(msg.status as RamCacheStatus)
          }
          return
        }
        if (msg.type === 'sessionDelta') {
          const deltaEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : null
          if (msg.delta && (deltaEpoch === null || deltaEpoch === this.sessionEpoch)) {
            this.options.onSessionDelta?.(msg.delta as SessionDelta)
          }
          return
        }
        if (msg.type === 'renderQueueSnapshot') {
          if (msg.snapshot) {
            this.options.onRenderQueueSnapshot?.(msg.snapshot as NativeRenderQueueSnapshot)
          }
          return
        }
        if (msg.type === 'commandError') {
          this.options.onCommandError?.(String(msg.what ?? 'command'), String(msg.message ?? 'unknown error'))
          return
        }
        if (typeof msg.id === 'number' && this.pending.has(msg.id)) {
          const entry = this.pending.get(msg.id)!
          this.pending.delete(msg.id)
          if (msg.type === 'error') entry.reject(new EngineRefusalError(String(msg.message ?? 'engine error')))
          else entry.resolve(msg)
        }
      })
      child.once('exit', (code) => {
        clearStartup()
        if (stderrBuf.trim()) {
          emitStderrLine(stderrBuf)
          stderrBuf = ''
        }
        if (this.child !== child) return
        const exitedPid = this.childPid
        this.options.onDiag?.(
          'worker',
          'worker.exit',
          { pid: exitedPid, code, ready, shuttingDown: this.shuttingDown },
          code !== 0 && !this.shuttingDown ? 'error' : 'info',
        )
        this.child = null
        this.childPid = 0
        this.readyPromise = null
        this.workerReady = false
        this.activeOpenGeneration = 0
        this.activeInfo = null
        this.options.onCacheStatus?.(this.emptyCacheStatus())
        this.forgetSlotsOut()
        this.clearViewportTables()
        this.dropViewerSurfaces()
        for (const entry of this.pending.values()) {
          entry.reject(new WorkerExitedError(`engine worker exited (${code})`, { exitCode: code }))
        }
        this.pending.clear()
        if (!ready) {
          if (!settled) {
            settled = true
            reject(new WorkerExitedError(`engine worker exited before ready (${code})`, { exitCode: code }))
          }
          return
        }
        if (!this.shuttingDown && code !== 0) {
          this.options.onCrash?.({ pid: exitedPid, exitCode: code })
          this.options.onDiag?.('worker', 'worker.crash', { pid: exitedPid, exitCode: code }, 'error')
          this.consecutiveCrashes += 1
          const limit = this.options.maxRestarts ?? 3
          if (this.consecutiveCrashes > limit) {
            this.options.onCommandError?.('recover', `engine crashed ${this.consecutiveCrashes} times in a row; automatic restart stopped`)
            return
          }
          const delay = (this.options.restartBackoffMs ?? 250) * 2 ** (this.consecutiveCrashes - 1)
          const recovery: Promise<void> = this.recoverAfterCrash(delay).finally(() => {
            if (this.recovering === recovery) this.recovering = null
          })
          this.recovering = recovery
          // The viewers reopen once the recovery is over, never inside it: a viewer open asked for meanwhile holds its
          // key while it waits for the recovery, so a recovery waiting for that key would wait for ever.
          void recovery.then(() => {
            if (this.recovering !== null || this.shuttingDown) return
            const reopen: Promise<void> = this.reopenViewers().finally(() => {
              if (this.reopeningViewers === reopen) this.reopeningViewers = null
            })
            this.reopeningViewers = reopen
          })
        }
      })
    })
    return this.readyPromise
  }

  private async recoverAfterCrash(delayMs: number): Promise<void> {
    const started = absNow()
    try {
      if (delayMs > 0 && !this.shuttingDown) {
        await new Promise<void>((resolve) => {
          const timer = setTimeout(() => {
            this.cancelBackoff = null
            resolve()
          }, delayMs)
          this.cancelBackoff = () => {
            clearTimeout(timer)
            this.cancelBackoff = null
            resolve()
          }
        })
      }
      if (this.shuttingDown) return
      await this.spawn(true)
      if (this.shuttingDown) return
      const child = this.child
      if (this.activeSession && child) {
        let rev = 0
        let projectJson = this.activeSession.projectJson
        let undoDepth = 0
        let redoDepth = 0
        try {
          const recovered = await this.sendWorkerRequest(
            child,
            {
              type: 'recoverJournal',
              journalPath: this.activeSession.journalPath,
              media: this.activeSession.media,
            },
            15000,
          )
          rev = Number(recovered.revision ?? 0)
          if (typeof recovered.projectJson === 'string' && recovered.projectJson.length > 0) {
            projectJson = recovered.projectJson
          }
          undoDepth = Number(recovered.undoDepth ?? 0)
          redoDepth = Number(recovered.redoDepth ?? 0)
        } catch {
          let fallbackJson = this.activeSession.projectJson
          if (this.activeSession.savedProjectPath) {
            try {
              const savedText = fs.readFileSync(this.activeSession.savedProjectPath, 'utf8')
              if (savedText.trim().length > 0) {
                fallbackJson = savedText
              }
            } catch {
              // Saved project file unavailable; use last known in-memory snapshot.
            }
          }
          projectJson = fallbackJson
          const opened = await this.sendWorkerRequest(
            child,
            {
              type: 'openWithJournal',
              projectJson: fallbackJson,
              journalPath: this.activeSession.journalPath,
              media: this.activeSession.media,
            },
            15000,
          )
          rev = Number(opened.revision ?? 0)
        }
        if (this.shuttingDown) return
        this.activeSession = {
          ...this.activeSession,
          projectJson,
        }
        this.options.onSessionRecovered?.({
          revision: rev,
          projectJson,
          undoDepth,
          redoDepth,
        })
      }
      if (this.lastOpen) {
        await this.openInternal(this.lastOpen, { fromRecovery: true })
        if (this.shuttingDown) return
        if (this.lastScopeConfig?.enabled) {
          this.configureScopes(
            this.lastScopeConfig.enabled,
            this.lastScopeConfig.mode,
            this.lastScopeConfig.intensity,
          )
        }
        const recoveryRequest = this.lastRequest > 0 ? this.lastRequest + 1 : undefined
        this.seek(this.lastSeekFrame, recoveryRequest)
      }
      const recoveryMs = absNow() - started
      this.options.onRecovered?.({ pid: this.childPid, recoveryMs })
      this.options.onDiag?.('worker', 'worker.recovered', { pid: this.childPid, recoveryMs: Math.round(recoveryMs) })
    } catch (error) {
      this.options.onCommandError?.('recover', error instanceof Error ? error.message : String(error))
    }
  }

  private clearViewportTables(): void {
    for (const entry of this.viewportTables.values()) {
      entry.table.clear()
    }
    this.viewportTables.clear()
  }

  private setViewportTable(attachment: ViewportAttachment): void {
    const table = new this.SurfaceTableCtor([...attachment.surfaceIds], this.childPid)
    const prev = this.viewportTables.get(attachment.viewportKey)
    if (prev) prev.table.clear()
    this.viewportTables.set(attachment.viewportKey, { table, attachment })
  }

  private releaseMessageFor(viewportKey: ViewportKey, openGen: number, slot: number, generation: number): Record<string, unknown> {
    if (viewportKey === 'program') {
      return { type: 'release', openGeneration: openGen, slot, generation }
    }
    if (viewportKey === 'scopes') {
      return { type: 'releaseScope', openGeneration: openGen, slot, generation }
    }
    return { type: 'releaseViewport', viewportKey, openGeneration: openGen, slot, generation }
  }

  private handleFrame(msg: Record<string, unknown>): void {
    const rawKey = String(msg.viewportKey ?? 'program')
    const viewportKey: ViewportKey = isViewportKey(rawKey) ? rawKey : 'program'
    const openGen = Number(msg.openGeneration)
    const slot = Number(msg.slot)
    const generation = Number(msg.generation)
    const request = Number(msg.request)
    const n = Number(msg.n)
    const entry = this.viewportTables.get(viewportKey)
    if (openGen !== this.activeOpenGeneration || !entry || !this.activeInfo) {
      this.framesDroppedStaleGen += 1
      if (openGen > this.activeOpenGeneration && this.child && this.workerReady) {
        this.post(this.releaseMessageFor(viewportKey, openGen, slot, generation))
      }
      this.options.onDiag?.('engine', 'frame.drop', {
        reason: 'staleGen',
        viewportKey,
        n,
        slot,
        request,
        msgOpenGen: openGen,
        activeOpenGen: this.activeOpenGeneration,
      })
      return
    }
    if (viewportKey === 'program' && Number.isFinite(request) && this.lastRequest > 0 && request < this.lastRequest) {
      this.framesDroppedStaleReq += 1
      this.post(this.releaseMessageFor(viewportKey, openGen, slot, generation))
      return
    }
    const target = this.options.getTargetFrame()
    if (!target) {
      this.framesDroppedNoTarget += 1
      this.options.onDiag?.('engine', 'frame.drop', { reason: 'noTarget', viewportKey, n, slot, request }, 'warn')
      this.post(this.releaseMessageFor(viewportKey, openGen, slot, generation))
      return
    }
    const receivedAt = absNow()
    const sentAt = Number(msg.sentAt ?? receivedAt)
    const readyAt = Number(msg.ready ?? receivedAt)
    const ipcHopMs = Math.max(0, receivedAt - sentAt)
    const readyToMainMs = Math.max(0, receivedAt - readyAt)
    const revision = Number(msg.revision)
    if (ipcHopMs > 50 || readyToMainMs > 100) {
      this.options.onDiag?.(
        'engine',
        'frame.slow',
        {
          viewportKey,
          n,
          slot,
          request,
          revision,
          ipcHopMs: Math.round(ipcHopMs),
          readyToMainMs: Math.round(readyToMainMs),
        },
        'warn',
      )
    }
    if (viewportKey === 'program') {
      this.options.onFrameDelivered?.({
        n,
        request,
        revision,
        at: receivedAt,
        ready: readyAt,
        ipcHopMs,
      })
    }
    let handle: Buffer
    try {
      handle = entry.table.handleFor(slot)
    } catch {
      this.options.onDiag?.('engine', 'frame.drop', { reason: 'handleForErr', viewportKey, n, slot, request }, 'error')
      this.post(this.releaseMessageFor(viewportKey, openGen, slot, generation))
      return
    }
    if (viewportKey === 'program') {
      this.framesDelivered += 1
      this.lastFrameN = n
      this.lastFrameRequest = request
      this.lastFrameRevision = revision
      this.lastFrameAt = receivedAt
    }
    const workerEpoch = this.workerEpoch
    const slotKey = `${workerEpoch}:${openGen}:${viewportKey}:${slot}:${generation}`
    let releaseSent = false
    const worker = this.child
    const sendRelease = () => {
      if (releaseSent) return
      releaseSent = true
      if (this.inFlightSlots.get(slotKey)?.release === sendRelease) this.inFlightSlots.delete(slotKey)
      if (this.workerEpoch === workerEpoch && this.child === worker) {
        this.post(this.releaseMessageFor(viewportKey, openGen, slot, generation))
      }
    }
    this.inFlightSlots.set(slotKey, { openGen, slot, generation, n, request, sentAt: receivedAt, release: sendRelease })
    const pixelFormat = entry.attachment.pixelFormat === 'rgbaf16' ? 'rgbaf16' : 'bgra'
    sendEngineFrame(
      target,
      {
        viewportKey,
        n,
        tick: Number(msg.tick),
        revision,
        request,
        fromCache: Boolean(msg.fromCache),
        handle: Uint8Array.from(handle),
        width: entry.attachment.width,
        height: entry.attachment.height,
        pixelFormat,
      },
      sendRelease,
    ).catch(() => {
      this.framesSendErrors += 1
      this.options.onDiag?.('engine', 'frame.drop', { reason: 'sendErr', viewportKey, n, slot, request }, 'error')
      this.options.onSendError?.()
      sendRelease()
    })
  }

  private handleScopeFrame(msg: Record<string, unknown>): void {
    const openGen = Number(msg.openGeneration)
    const entry = this.viewportTables.get('scopes')
    const slot = Number(msg.slot)
    const generation = Number(msg.generation)
    if (openGen !== this.activeOpenGeneration || !entry) {
      if (openGen > this.activeOpenGeneration && this.child && this.workerReady) {
        this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
      }
      return
    }
    const target = this.options.getTargetFrame()
    if (!target) {
      this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
      return
    }
    let handle: Buffer
    try {
      handle = entry.table.handleFor(slot)
    } catch {
      this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
      return
    }
    const workerEpoch = this.workerEpoch
    const slotKey = `${workerEpoch}:${openGen}:scopes:${slot}:${generation}`
    let releaseSent = false
    const worker = this.child
    const sendReleaseScope = () => {
      if (releaseSent) return
      releaseSent = true
      if (this.scopeSlotsOut.get(slotKey) === sendReleaseScope) this.scopeSlotsOut.delete(slotKey)
      if (this.workerEpoch === workerEpoch && this.child === worker) {
        this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
      }
    }
    this.scopeSlotsOut.set(slotKey, sendReleaseScope)
    sendEngineFrame(
      target,
      {
        viewportKey: 'scopes',
        stream: 'scopes',
        mode: String(msg.mode ?? 'parade'),
        n: 0,
        tick: 0,
        revision: 0,
        request: 0,
        handle: Uint8Array.from(handle),
        width: entry.attachment.width,
        height: entry.attachment.height,
        pixelFormat: 'bgra',
      },
      sendReleaseScope,
    ).catch(() => {
      sendReleaseScope()
    })
  }

  private handleViewerFrame(msg: Record<string, unknown>): void {
    const rawKey = String(msg.viewportKey ?? '')
    const record = isMediaViewerKey(rawKey) ? this.viewers.get(rawKey) : undefined
    const viewerGeneration = Number(msg.viewerGeneration)
    const slot = Number(msg.slot)
    const generation = Number(msg.generation)
    const request = Number(msg.request)
    const n = Number(msg.n)
    // A frame from a playback this host has retired: the worker closes that playback, so nothing goes back to it.
    // A frame from an open currently in flight arriving before `viewerOpened` is processed still holds a live ring slot and must be released.
    if (!record || !record.table || record.generation !== viewerGeneration || !isMediaViewerKey(rawKey)) {
      if (record) record.framesDroppedStaleGen += 1
      if (
        isMediaViewerKey(rawKey) &&
        this.pendingViewerGenerations.get(rawKey) === viewerGeneration &&
        this.child &&
        this.workerReady
      ) {
        this.post({ type: 'releaseViewer', viewportKey: rawKey, viewerGeneration, slot, generation })
      }
      return
    }
    const viewportKey = rawKey
    const worker = this.child
    const workerEpoch = this.workerEpoch
    const releaseNow = () =>
      this.post({ type: 'releaseViewer', viewportKey, viewerGeneration, slot, generation })
    if (Number.isFinite(request) && request < record.shownRequest) {
      record.framesDroppedStale += 1
      releaseNow()
      return
    }
    const target = this.options.getTargetFrame()
    if (!target) {
      this.options.onDiag?.('engine', 'viewer.frame.drop', { reason: 'noTarget', viewportKey, n, request }, 'warn')
      releaseNow()
      return
    }
    let handle: Buffer
    try {
      handle = record.table.handleFor(slot)
    } catch {
      this.options.onDiag?.('engine', 'viewer.frame.drop', { reason: 'handleForErr', viewportKey, n, slot }, 'error')
      releaseNow()
      return
    }
    record.framesDelivered += 1
    record.framesTotal += 1
    record.position = n
    const slotKey = `${workerEpoch}:${viewportKey}:${viewerGeneration}:${slot}:${generation}`
    let releaseSent = false
    const sendRelease = () => {
      if (releaseSent) return
      releaseSent = true
      if (this.viewerSlotsOut.get(slotKey)?.release === sendRelease) this.viewerSlotsOut.delete(slotKey)
      if (this.workerEpoch === workerEpoch && this.child === worker) releaseNow()
    }
    this.viewerSlotsOut.set(slotKey, { viewportKey, release: sendRelease })
    sendEngineFrame(
      target,
      {
        viewportKey,
        stream: 'viewer',
        n,
        tick: Number(msg.tick),
        revision: Number(msg.revision),
        request,
        fromCache: Boolean(msg.fromCache),
        handle: Uint8Array.from(handle),
        width: record.info?.width ?? 0,
        height: record.info?.height ?? 0,
        pixelFormat: record.pixelFormat,
      },
      sendRelease,
    ).catch(() => {
      this.framesSendErrors += 1
      this.options.onDiag?.('engine', 'viewer.frame.drop', { reason: 'sendErr', viewportKey, n, request }, 'error')
      this.options.onSendError?.()
      sendRelease()
    })
  }

  /** Runs one open or close for `key` after the previous one settled, so a table is never built from freed surfaces. */
  private serialViewer<T>(key: MediaViewerKey, op: () => Promise<T>): Promise<T> {
    const next = (this.viewerOps.get(key) ?? Promise.resolve()).then(op)
    const tail = next.then(
      () => {},
      () => {},
    )
    this.viewerOps.set(key, tail)
    void tail.then(() => {
      if (this.viewerOps.get(key) === tail) this.viewerOps.delete(key)
    })
    return next
  }

  private retireViewer(key: MediaViewerKey, record: ViewerRecord): void {
    record.table?.clear()
    record.table = null
    record.generation = 0
    record.info = null
    for (const [slotKey, out] of this.viewerSlotsOut) {
      if (out.viewportKey === key) this.viewerSlotsOut.delete(slotKey)
    }
  }

  /** The worker is gone, and with it every viewer's surfaces and the frames Chromium held; the specs stay for recovery. */
  private dropViewerSurfaces(): void {
    for (const [key, record] of this.viewers) this.retireViewer(key, record)
    this.viewerSlotsOut.clear()
  }

  /** Reopens, each after the open or close already queued on its key, the viewers the last crash retired. */
  private async reopenViewers(): Promise<void> {
    await Promise.all(
      [...this.viewers.keys()].map((key) =>
        this.serialViewer(key, async () => {
          const record = this.viewers.get(key)
          // A viewer closed meanwhile has no record; one opened again meanwhile already draws under its own generation.
          if (!record || record.generation > 0 || this.shuttingDown || !this.child || !this.workerReady) return
          try {
            await this.openViewerInternal(key, record.spec, record, true)
            this.viewerPost(key, { type: 'viewerSeek', frame: record.position, request: record.lastRequest || undefined }, 'seek')
          } catch (error) {
            if (this.shuttingDown) return
            this.options.onCommandError?.('recover', `${key} viewer: ${error instanceof Error ? error.message : String(error)}`)
          }
        }),
      ),
    )
  }

  private async openViewerInternal(
    key: MediaViewerKey,
    spec: MediaViewerSpec,
    previous: ViewerRecord | null,
    fromRecovery: boolean,
  ): Promise<MediaViewerInfo> {
    const generation = ++this.viewerGeneration
    this.pendingViewerGenerations.set(key, generation)
    if (previous) this.retireViewer(key, previous)
    const startedAt = absNow()
    this.options.onDiag?.('engine', 'viewer.open.start', {
      viewportKey: key,
      generation,
      mediaId: spec.mediaId,
      width: spec.width,
      height: spec.height,
      renderWidth: spec.renderWidth,
      renderHeight: spec.renderHeight,
      fromRecovery,
    })
    const viewerOpenTimeoutMs = Math.max(1, this.options.viewerOpenTimeoutMs ?? DEFAULT_VIEWER_OPEN_TIMEOUT_MS)
    try {
      const res = await this.request(
        { type: 'openViewer', viewportKey: key, viewerGeneration: generation, spec, ring: this.options.viewerRing ?? DEFAULT_VIEWER_RING },
        viewerOpenTimeoutMs,
      )
      const native = res.info as EnginePlaybackInfo
      let table: NativeSurfaceTable
      try {
        table = new this.SurfaceTableCtor([...native.surfaceIds], this.childPid)
      } catch (err) {
        if (this.child && this.workerReady) {
          await this.sendWorkerRequest(this.child, { type: 'closeViewer', viewportKey: key }, 5000).catch(() => {})
        }
        throw err
      }
      const info: MediaViewerInfo = {
        viewportKey: key,
        mediaId: spec.mediaId,
        generation,
        openMs: Number(res.openMs ?? 0),
        frames: native.frames,
        width: native.width,
        height: native.height,
        rate: { num: native.rateNum, den: native.rateDen },
        preroll: Math.min(native.ring, this.options.viewerPreroll ?? DEFAULT_VIEWER_PREROLL),
      }
      const record: ViewerRecord = previous ?? {
        spec,
        generation: 0,
        table: null,
        info: null,
        pixelFormat: 'bgra',
        shownRequest: 0,
        lastRequest: 0,
        position: 0,
        monitor: null,
        framesDelivered: 0,
        framesTotal: 0,
        framesDroppedStale: 0,
        framesDroppedStaleGen: 0,
      }
      if (!fromRecovery) {
        // A fresh open takes the renderer's numbering as it comes: a reloaded renderer counts a key's requests from 1
        // again, and the retired playback's frames are already dropped by generation.
        record.position = 0
        record.shownRequest = 0
        record.lastRequest = 0
      }
      record.spec = spec
      record.generation = generation
      record.table = table
      record.info = info
      record.pixelFormat = native.pixelFormat === 'rgbaf16' ? 'rgbaf16' : 'bgra'
      this.viewers.set(key, record)
      if (record.monitor) this.viewerPost(key, { type: 'viewerSetMonitor', ...record.monitor }, 'setMonitor')
      this.options.onDiag?.('engine', 'viewer.open.ok', {
        viewportKey: key,
        generation,
        openMs: info.openMs,
        roundTripMs: Math.round(absNow() - startedAt),
        frames: info.frames,
        width: info.width,
        height: info.height,
        ring: native.ring,
        fromRecovery,
        replaced: res.closedReport ?? null,
      })
      return info
    } catch (error) {
      this.viewers.delete(key)
      if (error instanceof TransportTimeoutError && this.child && this.workerReady) {
        // The worker may still finish opening the viewer after the IPC timeout; reap it so no handle or surface leaks.
        void this.sendWorkerRequest(this.child, { type: 'closeViewer', viewportKey: key }, 5000).catch(() => {})
      }
      this.options.onDiag?.(
        'engine',
        'viewer.open.err',
        { viewportKey: key, generation, fromRecovery, message: error instanceof Error ? error.message : String(error) },
        'error',
      )
      throw error
    } finally {
      if (this.pendingViewerGenerations.get(key) === generation) {
        this.pendingViewerGenerations.delete(key)
      }
    }
  }

  /** Opens (or reopens) the media viewer for `key` on its own native playback, independent of the program. */
  openViewer(key: MediaViewerKey, spec: MediaViewerSpec): Promise<MediaViewerInfo> {
    if (this.shuttingDown) return Promise.reject(new Error('EngineHost is shutting down'))
    if (!isMediaViewerKey(key)) return Promise.reject(new Error(`${String(key)} is not a media viewer key`))
    if (typeof spec?.path !== 'string' || !path.isAbsolute(spec.path)) {
      return Promise.reject(new Error('a media viewer needs the absolute path of its file'))
    }
    const copy: MediaViewerSpec = { ...spec, rate: { num: Number(spec.rate?.num), den: Number(spec.rate?.den) } }
    return this.serialViewer(key, () => this.openViewerInternal(key, copy, this.viewers.get(key) ?? null, false))
  }

  closeViewer(key: MediaViewerKey): Promise<void> {
    if (!isMediaViewerKey(key)) return Promise.resolve()
    return this.serialViewer(key, async () => {
      const record = this.viewers.get(key)
      if (!record) return
      this.viewers.delete(key)
      const generation = record.generation
      this.retireViewer(key, record)
      if (!this.child || !this.workerReady) return
      const res = await this.sendWorkerRequest(this.child, { type: 'closeViewer', viewportKey: key }, 10000)
      this.options.onDiag?.('engine', 'viewer.close', {
        viewportKey: key,
        generation,
        framesDelivered: record.framesTotal,
        closedReport: res.closedReport ?? null,
        counts: res.counts ?? null,
      })
    })
  }

  /** Closes every open viewer: the renderer that drove them is gone (it reloaded, navigated or crashed). */
  closeAllViewers(): Promise<void> {
    return Promise.all([...this.viewers.keys()].map((key) => this.closeViewer(key))).then(() => undefined)
  }

  viewerInfo(key: MediaViewerKey): MediaViewerInfo | null {
    const record = isMediaViewerKey(key) ? this.viewers.get(key) : undefined
    return record && record.generation > 0 ? record.info : null
  }

  private viewerPost(key: MediaViewerKey, msg: Record<string, unknown>, what: string): void {
    const record = this.viewers.get(key)
    if (record && record.generation > 0 && this.child && this.workerReady) {
      this.post({ ...msg, viewportKey: key, viewerGeneration: record.generation })
      return
    }
    this.options.onDiag?.('engine', `viewer.cmd.${what}`, { viewportKey: key, dropped: true }, 'warn')
  }

  private noteViewerRequest(key: MediaViewerKey, request: number, presents: boolean, frame?: number): void {
    const record = this.viewers.get(key)
    if (!record || !Number.isFinite(request)) return
    record.lastRequest = Math.max(record.lastRequest, request)
    if (presents) record.shownRequest = Math.max(record.shownRequest, request)
    if (frame !== undefined) record.position = frame
  }

  viewerPlay(key: MediaViewerKey, from: number, options: PlayOptions, request: number): void {
    this.noteViewerRequest(key, request, true, from)
    this.viewerPost(
      key,
      {
        type: 'viewerPlay',
        frame: from,
        request,
        end: options.end,
        rateNum: options.rate?.num,
        rateDen: options.rate?.den,
        loopFrom: options.loopFrom,
      },
      'play',
    )
  }

  viewerPlayReverse(key: MediaViewerKey, from: number, speed: number, request: number): void {
    this.noteViewerRequest(key, request, true, from)
    this.viewerPost(key, { type: 'viewerPlayReverse', frame: from, speed, request }, 'playReverse')
  }

  viewerStop(key: MediaViewerKey, request: number): void {
    this.noteViewerRequest(key, request, true)
    this.viewerPost(key, { type: 'viewerStop', request }, 'stop')
  }

  viewerSeek(key: MediaViewerKey, frame: number, request: number): void {
    this.noteViewerRequest(key, request, true, frame)
    this.viewerPost(key, { type: 'viewerSeek', frame, request }, 'seek')
  }

  /** Fills the viewer's frame cache over `[from, end)`. It presents nothing, so it never raises the stale threshold. */
  viewerWarm(key: MediaViewerKey, from: number, end: number, request: number): void {
    this.noteViewerRequest(key, request, false)
    this.viewerPost(key, { type: 'viewerWarm', frame: from, end, request }, 'warm')
  }

  viewerStartAudio(key: MediaViewerKey, request: number, fromFrame?: number): void {
    this.viewerPost(key, { type: 'viewerStartAudio', request, fromFrame }, 'startAudio')
  }

  viewerSetMonitor(key: MediaViewerKey, volume: number, muted: boolean): void {
    const record = this.viewers.get(key)
    if (record) record.monitor = { volume, muted }
    this.viewerPost(key, { type: 'viewerSetMonitor', volume, muted }, 'setMonitor')
  }

  async viewerTelemetry(key: MediaViewerKey): Promise<MediaViewerTelemetry> {
    const record = this.viewers.get(key)
    if (!record || record.generation <= 0 || !this.child || !this.workerReady || this.shuttingDown) {
      return silentViewerTelemetry()
    }
    const res = await this.sendWorkerRequest(
      this.child,
      { type: 'viewerTelemetry', viewportKey: key, viewerGeneration: record.generation },
      5000,
    )
    return (res.telemetry as MediaViewerTelemetry) ?? silentViewerTelemetry()
  }

  private post(msg: Record<string, unknown>): void {
    this.child?.postMessage(msg)
  }

  private sendWorkerRequest(
    child: UtilityProcess,
    msg: Record<string, unknown>,
    timeoutMs: number,
  ): Promise<Record<string, unknown>> {
    const id = this.nextId++
    const operation = String(msg.type)
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(
          new TransportTimeoutError(`engine worker timed out waiting for ${operation}`, {
            operation,
            timeoutMs,
          }),
        )
      }, timeoutMs)
      this.pending.set(id, {
        resolve: (value) => {
          clearTimeout(timer)
          resolve(value)
        },
        reject: (err) => {
          clearTimeout(timer)
          reject(err)
        },
      })
      try {
        child.postMessage({ ...msg, id })
      } catch (err) {
        this.pending.delete(id)
        clearTimeout(timer)
        reject(
          new WorkerExitedError(err instanceof Error ? err.message : String(err), {
            cause: err instanceof Error ? err : undefined,
          }),
        )
      }
    })
  }

  private async request(
    msg: Record<string, unknown>,
    timeoutMs = 30000,
    fromRecovery = false,
  ): Promise<Record<string, unknown>> {
    await this.spawn(fromRecovery)
    const child = this.child
    if (!child) {
      throw new WorkerExitedError(`engine worker is not running for ${String(msg.type)}`)
    }
    return this.sendWorkerRequest(child, msg, timeoutMs)
  }

  private appendPatch(list: PatchRecord[], entry: PatchRecord): void {
    const last = list[list.length - 1]
    if (!last || entry.revision > last.revision) {
      list.push(entry)
      return
    }
    const idx = list.findIndex((p) => p.revision === entry.revision)
    if (idx >= 0) {
      list[idx] = entry
    } else {
      list.push(entry)
      list.sort((a, b) => a.revision - b.revision)
    }
  }

  private async openInternal(
    params: EngineOpenParams,
    options: { fromRecovery: boolean },
  ): Promise<EnginePlaybackInfo> {
    this.openInFlight = true
    this.activeOpenGeneration = 0
    this.activeInfo = null
    this.forgetSlotsOut()
    this.clearViewportTables()
    if (!options.fromRecovery) {
      this.lastRequest = 0
    }
    const openedSnapshotVersion = this.snapshotVersion
    const openedRevision = params.revision
    const openStartedAt = absNow()
    this.options.onDiag?.('engine', 'open.start', {
      revision: params.revision,
      ring: params.ring,
      width: params.playerWidth,
      height: params.playerHeight,
      quality: params.quality ?? 1,
      mediaCount: Object.keys(params.media).length,
      fromRecovery: options.fromRecovery,
    })
    try {
      const res = await this.request({ type: 'open', ...params }, 30000, options.fromRecovery)
      if (res.closedReport) this.options.onClosedReport?.(res.closedReport as EngineClosedReport)
      const info = res.info as EnginePlaybackInfo
      this.clearViewportTables()
      try {
        this.setViewportTable({
          viewportKey: 'program',
          width: info.width,
          height: info.height,
          ring: info.ring,
          pixelFormat: info.pixelFormat,
          surfaceIds: info.surfaceIds,
        })
        if (Array.isArray(info.scopeSurfaceIds) && info.scopeSurfaceIds.length > 0) {
          this.setViewportTable({
            viewportKey: 'scopes',
            width: 1024,
            height: 512,
            ring: info.scopeSurfaceIds.length,
            pixelFormat: 'bgra',
            surfaceIds: info.scopeSurfaceIds,
          })
        }
      } catch (err) {
        this.activeOpenGeneration = 0
        this.activeInfo = null
        this.options.onCacheStatus?.(this.emptyCacheStatus())
        this.clearViewportTables()
        if (this.child && this.workerReady) {
          await this.sendWorkerRequest(this.child, { type: 'close' }, 5000).catch(() => {})
        }
        throw err
      }
      const openedGen = Number(res.openGeneration)
      this.activeOpenGeneration = openedGen
      this.activeInfo = info
      void this.cacheStatus()
        .then((status) => {
          if (this.activeOpenGeneration === openedGen) {
            this.options.onCacheStatus?.(status)
          }
        })
        .catch(() => {})
      this.options.onDiag?.('engine', 'open.ok', {
        durationMs: Math.round(absNow() - openStartedAt),
        phases: res.phases,
        openGeneration: this.activeOpenGeneration,
        frames: info.frames,
        width: info.width,
        height: info.height,
        rateNum: info.rateNum,
        rateDen: info.rateDen,
        ring: info.ring,
        adapter: info.adapter,
        pixelFormat: info.pixelFormat,
      })
      if (this.lastScopeConfig?.enabled) {
        this.post({ type: 'configureScopes', ...this.lastScopeConfig })
      }
      if (Object.keys(this.lastProxies).length > 0) {
        this.post({ type: 'setProxies', proxies: this.lastProxies })
      }
      if (this.lastMonitor) {
        this.post({ type: 'setMonitorAudio', ...this.lastMonitor })
      }
      if (this.lastCameraView) {
        this.post({ type: 'setCameraView', optionsJson: JSON.stringify(this.lastCameraView) })
      }
      if (this.lastMulticamView) {
        this.post({ type: 'setMulticamView', specJson: JSON.stringify(this.lastMulticamView) })
      }

      const usedSession = res.usedSession === true || this.activeSession !== null
      if (!usedSession) {
        let replayedRevision = openedRevision
        if (
          this.lastSnapshot &&
          (this.snapshotVersion !== openedSnapshotVersion ||
            this.lastSnapshot.revision > openedRevision ||
            this.lastSnapshot.text !== params.project)
        ) {
          this.post({
            type: 'snapshot',
            text: this.lastSnapshot.text,
            revision: this.lastSnapshot.revision,
            media: this.lastSnapshot.media,
          })
          replayedRevision = this.lastSnapshot.revision
        }
        for (const patch of this.patchesSinceSnapshot) {
          if (patch.revision > replayedRevision) {
            this.post({
              type: 'patch',
              text: patch.text,
              revision: patch.revision,
              media: patch.media,
            })
            replayedRevision = patch.revision
          }
        }
      }
      return info
    } catch (error) {
      this.activeOpenGeneration = 0
      this.activeInfo = null
      this.clearViewportTables()
      this.options.onDiag?.(
        'engine',
        'open.err',
        {
          durationMs: Math.round(absNow() - openStartedAt),
          message: error instanceof Error ? error.message : String(error),
        },
        'error',
      )
      throw error
    } finally {
      this.openInFlight = false
    }
  }

  private drainOpenQueue(): void {
    if (this.openLoopPromise) return
    this.openLoopPromise = (async () => {
      try {
        while (this.pendingOpen && !this.shuttingDown) {
          if (this.recovering) {
            await this.recovering
            if (this.shuttingDown) break
          }
          const next = this.pendingOpen
          if (!next) break
          this.pendingOpen = null
          this.lastOpen = next.params
          this.lastSnapshot = next.snapshot
          this.snapshotVersion += 1
          this.patchesSinceSnapshot = next.patches
          try {
            const info = await this.openInternal(next.params, { fromRecovery: false })
            for (const w of next.waiters) w.resolve(info)
          } catch (err) {
            const error = err instanceof Error ? err : new Error(String(err))
            for (const w of next.waiters) w.reject(error)
          }
        }
        if (this.shuttingDown && this.pendingOpen) {
          const cancelled = this.pendingOpen
          this.pendingOpen = null
          for (const w of cancelled.waiters) w.reject(new Error('EngineHost is shutting down'))
        }
      } finally {
        this.openLoopPromise = null
        if (this.pendingOpen && !this.shuttingDown) {
          this.drainOpenQueue()
        }
      }
    })()
  }

  open(params: EngineOpenParams): Promise<EnginePlaybackInfo> {
    if (this.shuttingDown) {
      return Promise.reject(new Error('EngineHost is shutting down'))
    }
    this.openCalls += 1
    return new Promise<EnginePlaybackInfo>((resolve, reject) => {
      const clonedParams: EngineOpenParams = { ...params, media: { ...params.media } }
      const snapshot: SnapshotRecord = {
        text: params.project,
        revision: params.revision,
        media: { ...params.media },
      }
      if (this.pendingOpen) {
        this.pendingOpen.params = clonedParams
        this.pendingOpen.snapshot = snapshot
        this.pendingOpen.patches = []
        this.pendingOpen.waiters.push({ resolve, reject })
      } else {
        this.pendingOpen = {
          params: clonedParams,
          snapshot,
          patches: [],
          waiters: [{ resolve, reject }],
        }
      }
      this.drainOpenQueue()
    })
  }

  setProxies(proxies: Record<string, string>): void {
    this.lastProxies = { ...proxies }
    if (this.activeOpenGeneration > 0) {
      this.post({ type: 'setProxies', proxies })
    }
  }

  async probeMedia(absPath: string): Promise<Record<string, unknown>> {
    const res = await this.request({ type: 'probeMedia', path: absPath }, 60000)
    return res.result as Record<string, unknown>
  }

  async extractThumbnail(
    absPath: string,
    atSeconds: number,
    width: number,
    height: number,
    outPath: string,
  ): Promise<string> {
    const res = await this.request(
      { type: 'extractThumbnail', path: absPath, atSeconds, width, height, outPath },
      60000,
    )
    return String(res.outPath)
  }

  async extractFilmstrip(
    absPath: string,
    timestamps: readonly number[],
    tileWidth: number,
    tileHeight: number,
    outDir: string,
  ): Promise<Array<{ timestamp: number; width: number; height: number; path: string }>> {
    const res = await this.request(
      { type: 'extractFilmstrip', path: absPath, timestamps, tileWidth, tileHeight, outDir },
      120000,
    )
    return res.tiles as Array<{ timestamp: number; width: number; height: number; path: string }>
  }

  async generateProxy(
    mediaId: string,
    source: string,
    outPath: string,
  ): Promise<{ path: string; width: number; height: number; frames: number; bytes: number; codec: string }> {
    const res = await this.request({ type: 'generateProxy', mediaId, source, outPath }, 600000)
    return res.summary as {
      path: string
      width: number
      height: number
      frames: number
      bytes: number
      codec: string
    }
  }

  async cancelProxy(mediaId: string): Promise<void> {
    if (this.child === null || this.shuttingDown) return
    await this.request({ type: 'cancelProxy', mediaId }, 10000)
  }

  configureScopes(enabled: boolean, mode: string, intensity?: number): void {
    this.lastScopeConfig = { enabled, mode, intensity }
    if (this.activeOpenGeneration > 0 && !this.openInFlight && this.child && this.workerReady) {
      this.post({ type: 'configureScopes', enabled, mode, intensity })
    }
  }

  setMonitorAudio(volume: number, muted: boolean): void {
    this.lastMonitor = { volume, muted }
    if (this.activeOpenGeneration > 0 && !this.openInFlight && this.child && this.workerReady) {
      this.post({ type: 'setMonitorAudio', volume, muted })
    }
  }

  /** Plays a mixer fader or pan move before its command commits; dropped when no engine is open. */
  setMixerLive(stripId: string, volumeDb?: number, pan?: number): void {
    if (this.activeOpenGeneration > 0 && !this.openInFlight && this.child && this.workerReady) {
      this.post({ type: 'setMixerLive', stripId, volumeDb, pan })
    }
  }

  releaseMixerLive(stripId: string): void {
    if (this.activeOpenGeneration > 0 && !this.openInFlight && this.child && this.workerReady) {
      this.post({ type: 'releaseMixerLive', stripId })
    }
  }

  async audioTelemetry(): Promise<AudioTelemetry> {
    if (this.activeOpenGeneration === 0) {
      return EMPTY_AUDIO_TELEMETRY
    }
    const res = await this.request({ type: 'audioTelemetry' }, 5000)
    return res.telemetry as AudioTelemetry
  }

  async extractWaveform(
    absPath: string,
    samplesPerSecond?: number,
  ): Promise<{ peaks: Float32Array; duration: number; samplesPerSecond: number }> {
    const res = await this.request({ type: 'extractWaveform', path: absPath, samplesPerSecond }, 120000)
    const w = res.waveform as { peaks: Float32Array | number[]; duration: number; samplesPerSecond: number }
    return {
      peaks: w.peaks instanceof Float32Array ? w.peaks : new Float32Array(w.peaks),
      duration: w.duration,
      samplesPerSecond: w.samplesPerSecond,
    }
  }

  /**
   * Local transcription in the engine process; resolves to the transcript JSON (source seconds). Rejects with
   * "cancelled" after `transcribeCancel(jobId)` and with "over budget: {neededBytes, budgetBytes}" when the memory
   * budget cannot grant the reservation and `allowOverBudget` is not set.
   */
  async transcribeMedia(req: {
    readonly jobId: string
    readonly path: string
    readonly modelsRoot: string
    readonly runtimePath: string
    readonly modelId: string
    readonly language?: string
    readonly allowOverBudget?: boolean
  }): Promise<string> {
    const res = await this.request({ type: 'transcribeMedia', ...req }, 6 * 60 * 60 * 1000)
    return String(res.transcript ?? '')
  }

  async transcribeProgress(jobId: string): Promise<{ stage: string; progress: number } | null> {
    const res = await this.request({ type: 'transcribeProgress', jobId }, 10000)
    return (res.progress ?? null) as { stage: string; progress: number } | null
  }

  async transcribeCancel(jobId: string): Promise<boolean> {
    const res = await this.request({ type: 'transcribeCancel', jobId }, 10000)
    return res.cancelled === true
  }

  async transcribeReservation(
    modelId: string,
    seconds: number,
  ): Promise<{ neededBytes: number; budgetBytes: number }> {
    const res = await this.request({ type: 'transcribeReservation', modelId, seconds }, 10000)
    return res.reservation as { neededBytes: number; budgetBytes: number }
  }

  async subtitlesParse(text: string, format: string): Promise<SubtitleCueInfo[]> {
    const res = await this.request({ type: 'subtitlesParse', text, format }, 30000)
    return (res.cues ?? []) as SubtitleCueInfo[]
  }

  async subtitlesWrite(cues: readonly SubtitleCueInfo[], format: string): Promise<string> {
    const res = await this.request({ type: 'subtitlesWrite', cues, format }, 30000)
    return String(res.text ?? '')
  }

  /** The transcript's pauses of at least `minGap` seconds (source seconds; `Transcript::pauses` in editor-core). */
  async transcriptPauses(
    transcriptJson: string,
    minGap: number,
    window?: { readonly start: number; readonly end: number },
  ): Promise<{ start: number; end: number }[]> {
    const res = await this.request({ type: 'transcriptPauses', transcriptJson, minGap, window }, 30000)
    return (res.pauses ?? []) as { start: number; end: number }[]
  }

  /** Every transcript's words as the open session's main timeline plays them (timeline seconds, cut parts left out). */
  async captionsForProject(
    transcripts: readonly { readonly mediaId: string; readonly transcriptJson: string }[],
  ): Promise<SubtitleCueInfo[]> {
    const res = await this.request({ type: 'captionsForProject', transcripts }, 30000)
    return (res.cues ?? []) as SubtitleCueInfo[]
  }

  async visionModels(modelsRoot: string): Promise<VisionModelInfo[]> {
    const res = await this.request({ type: 'visionModels', modelsRoot }, 10000)
    return (res.models ?? []) as VisionModelInfo[]
  }

  async visionInstallPart(modelsRoot: string, modelId: string, fileName: string): Promise<void> {
    await this.request({ type: 'visionInstallPart', modelsRoot, modelId, fileName }, 120000)
  }

  async visionRemoveModel(modelsRoot: string, modelId: string): Promise<boolean> {
    const res = await this.request({ type: 'visionRemoveModel', modelsRoot, modelId }, 30000)
    return res.removed === true
  }

  async decodeAudioMono16k(absPath: string): Promise<Float32Array> {
    const res = await this.request({ type: 'decodeAudioMono16k', path: absPath }, 120000)
    const samples = res.samples as Float32Array | number[] | Uint8Array | ArrayBuffer
    if (samples instanceof Float32Array) return samples
    if (Array.isArray(samples)) return new Float32Array(samples)
    if (ArrayBuffer.isView(samples)) {
      return new Float32Array(samples.buffer, samples.byteOffset, Math.floor(samples.byteLength / 4))
    }
    return new Float32Array(samples)
  }

  async exportCapabilities(): Promise<{ codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }> {
    const res = await this.request({ type: 'exportCapabilities' }, 10000)
    return res.capabilities as { codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }
  }

  async builtinColorConfigs(): Promise<string[]> {
    const res = await this.request({ type: 'builtinColorConfigs' }, 10000)
    return (res.configs as string[]) ?? []
  }

  async describeColorConfig(config: string): Promise<ColorConfigDescription> {
    const res = await this.request({ type: 'describeColorConfig', config }, 30000)
    return res.description as ColorConfigDescription
  }

  async startExport(req: Record<string, unknown>): Promise<string> {
    const res = await this.request({ type: 'startExport', req }, 30000)
    return String(res.jobId ?? '')
  }

  async exportProgress(jobId: string): Promise<Record<string, unknown>> {
    const res = await this.request({ type: 'exportProgress', jobId }, 10000)
    return (res.progress as Record<string, unknown>) ?? {}
  }

  async cancelExport(jobId: string): Promise<boolean> {
    const res = await this.request({ type: 'cancelExport', jobId }, 10000)
    return Boolean(res.cancelled)
  }

  async stabilizationMethods(): Promise<unknown[]> {
    const res = await this.request({ type: 'stabilizationMethods' }, 15000)
    return Array.isArray(res.methods) ? res.methods : []
  }

  async probeStabilization(absPath: string): Promise<Record<string, unknown>> {
    const res = await this.request({ type: 'probeStabilization', path: absPath }, 60000)
    return (res.result as Record<string, unknown>) ?? {}
  }

  async renderProjectFrame(
    projectJson: string,
    frame: number,
    mediaFiles?: Record<string, string>,
  ): Promise<string> {
    const res = await this.request(
      { type: 'renderProjectFrame', projectJson, frame, mediaFiles },
      60000,
    )
    return String(res.dataUri ?? '')
  }

  play(frame: number, request?: number): void {
    this.lastSeekFrame = frame
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    const sent = !this.openInFlight && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'play', frame, request })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.play',
      {
        frame,
        request,
        openInFlight: this.openInFlight,
        activeOpenGen: this.activeOpenGeneration,
        workerReady: this.workerReady,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  playSpan(frame: number, end: number | undefined, rateNum: number, rateDen: number, loopFrom: number | undefined, request?: number): void {
    this.lastSeekFrame = frame
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    const sent = !this.openInFlight && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'playSpan', frame, end, rateNum, rateDen, loopFrom, request })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.playSpan',
      {
        frame,
        end,
        rateNum,
        rateDen,
        loopFrom,
        request,
        openInFlight: this.openInFlight,
        activeOpenGen: this.activeOpenGeneration,
        workerReady: this.workerReady,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  /** Reverse shuttle on the program from `frame` at `speed` (1, 2 or 4); the engine plays reverse audio itself. */
  playReverse(frame: number, speed: number, request?: number): void {
    this.lastSeekFrame = frame
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    const sent = !this.openInFlight && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'playReverse', frame, speed, request })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.playReverse',
      {
        frame,
        speed,
        request,
        openInFlight: this.openInFlight,
        activeOpenGen: this.activeOpenGeneration,
        workerReady: this.workerReady,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  stop(request?: number): void {
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    const sent = !this.openInFlight && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'stop', request })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.stop',
      {
        request,
        openInFlight: this.openInFlight,
        activeOpenGen: this.activeOpenGeneration,
        workerReady: this.workerReady,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  seek(frame: number, request?: number): void {
    this.lastSeekFrame = frame
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    const sent = !this.openInFlight && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'seek', frame, request })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.seek',
      {
        frame,
        request,
        openInFlight: this.openInFlight,
        activeOpenGen: this.activeOpenGeneration,
        workerReady: this.workerReady,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  startAudio(request: number, fromFrame?: number): void {
    const sent = !this.openInFlight && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'startAudio', request, fromFrame })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.startAudio',
      { request, fromFrame, dropped: !sent },
      sent ? 'info' : 'warn',
    )
  }

  async setCameraView(options: CameraViewOptions | null): Promise<void> {
    this.lastCameraView = options
    if (
      this.shuttingDown ||
      this.openInFlight ||
      this.activeOpenGeneration <= 0 ||
      !this.child ||
      !this.workerReady
    ) {
      return
    }
    await this.sendWorkerRequest(
      this.child,
      { type: 'setCameraView', optionsJson: options ? JSON.stringify(options) : null },
      5000,
    )
  }

  async setMulticamView(spec: MulticamViewSpec | null): Promise<void> {
    this.lastMulticamView = spec
    if (
      this.shuttingDown ||
      this.openInFlight ||
      this.activeOpenGeneration <= 0 ||
      !this.child ||
      !this.workerReady
    ) {
      return
    }
    await this.sendWorkerRequest(
      this.child,
      { type: 'setMulticamView', specJson: spec ? JSON.stringify(spec) : null },
      5000,
    )
  }

  private emptyCacheStatus(): RamCacheStatus {
    return {
      cachedRanges: [],
      cachedFrames: 0,
      budgetBytes: 0,
      usedBytes: 0,
      active: false,
      state: 'idle',
      currentFrame: null,
      rangeStart: 0,
      rangeEnd: 0,
      totalFrames: this.activeInfo?.frames ?? 0,
      version: 0,
    }
  }

  async ramPreview(from: number, end?: number, request?: number): Promise<number> {
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    if (this.shuttingDown || this.openInFlight || this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) {
      return request ?? 0
    }
    const res = await this.sendWorkerRequest(this.child, { type: 'ramPreview', from, end, request }, 5000)
    const assigned = Number(res.request ?? request ?? 0)
    if (assigned > 0) this.lastRequest = Math.max(this.lastRequest, assigned)
    this.options.onDiag?.('engine', 'cmd.ramPreview', { from, end, request: assigned })
    return assigned
  }

  async cacheStatus(): Promise<RamCacheStatus> {
    if (this.shuttingDown || this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) {
      return this.emptyCacheStatus()
    }
    const res = await this.sendWorkerRequest(this.child, { type: 'cacheStatus' }, 5000)
    return (res.status as RamCacheStatus) ?? this.emptyCacheStatus()
  }

  async close(): Promise<void> {
    const calls = this.openCalls
    this.lastOpen = null
    this.lastSnapshot = null
    this.patchesSinceSnapshot = []
    this.lastCameraView = null
    this.lastMulticamView = null
    while (this.recovering || this.openLoopPromise) await (this.recovering ?? this.openLoopPromise)
    if (this.openCalls !== calls || this.shuttingDown) return
    this.lastOpen = null
    this.lastSnapshot = null
    this.patchesSinceSnapshot = []
    this.lastCameraView = null
    this.lastMulticamView = null
    if (this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) return
    const child = this.child
    this.activeOpenGeneration = 0
    this.activeInfo = null
    this.forgetSlotsOut()
    this.clearViewportTables()
    this.options.onCacheStatus?.(this.emptyCacheStatus())
    const res = await this.sendWorkerRequest(child, { type: 'close' }, 10000)
    if (res.closedReport) this.options.onClosedReport?.(res.closedReport as EngineClosedReport)
    this.options.onDiag?.('engine', 'cmd.close', { counts: res.counts ?? null })
  }

  async clearRamCache(): Promise<void> {
    if (this.shuttingDown || this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) {
      return
    }
    await this.sendWorkerRequest(this.child, { type: 'clearRamCache' }, 5000)
    this.options.onDiag?.('engine', 'cmd.clearRamCache')
  }

  documentSnapshot(text: string, revision: number, media?: Record<string, string>): void {
    const clonedMedia = media ? { ...media } : undefined
    const mediaCount = media ? Object.keys(media).length : 0
    if (this.pendingOpen) {
      this.pendingOpen.snapshot = { text, revision, media: clonedMedia }
      this.pendingOpen.patches = []
      if (media && mediaCount > 0) {
        this.pendingOpen.params.media = { ...this.pendingOpen.params.media, ...media }
      }
      this.options.onDiag?.('engine', 'cmd.snapshot', {
        revision,
        bytes: text.length,
        mediaCount,
        queued: true,
        dropped: false,
      })
      return
    }
    if (this.lastOpen) {
      this.lastOpen.project = text
      this.lastOpen.revision = revision
      if (media && mediaCount > 0) {
        this.lastOpen.media = { ...this.lastOpen.media, ...media }
      }
    }
    this.lastSnapshot = { text, revision, media: clonedMedia }
    this.snapshotVersion += 1
    this.patchesSinceSnapshot = []
    const sent =
      !this.openInFlight && !this.recovering && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'snapshot', text, revision, media })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.snapshot',
      {
        revision,
        bytes: text.length,
        mediaCount,
        queued: false,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  documentPatch(text: string, revision: number, media?: Record<string, string>): void {
    const clonedMedia = media ? { ...media } : undefined
    const mediaCount = media ? Object.keys(media).length : 0
    if (this.pendingOpen) {
      if (media && mediaCount > 0) {
        this.pendingOpen.params.media = { ...this.pendingOpen.params.media, ...media }
      }
      this.appendPatch(this.pendingOpen.patches, { text, revision, media: clonedMedia })
      this.options.onDiag?.('engine', 'cmd.patch', {
        revision,
        bytes: text.length,
        mediaCount,
        queued: true,
        dropped: false,
      })
      return
    }
    if (this.lastOpen && media && mediaCount > 0) {
      this.lastOpen.media = { ...this.lastOpen.media, ...media }
    }
    this.appendPatch(this.patchesSinceSnapshot, { text, revision, media: clonedMedia })
    const sent =
      !this.openInFlight && !this.recovering && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'patch', text, revision, media })
    }
    this.options.onDiag?.(
      'engine',
      'cmd.patch',
      {
        revision,
        bytes: text.length,
        mediaCount,
        queued: false,
        dropped: !sent,
      },
      sent ? 'info' : 'warn',
    )
  }

  clearPreviewPatch(compositionId?: string): void {
    this.patchesSinceSnapshot = []
    if (this.lastOpen && compositionId !== undefined) {
      this.lastOpen.compositionId = compositionId
    }
    const sent =
      !this.openInFlight && !this.recovering && this.activeOpenGeneration > 0 && Boolean(this.child) && this.workerReady
    if (sent) {
      this.post({ type: 'clearPreviewPatch', compositionId: compositionId ?? this.lastOpen?.compositionId ?? null })
    }
  }

  async closeSession(): Promise<void> {
    this.sessionEpoch += 1
    this.lastSnapshot = null
    this.patchesSinceSnapshot = []
    this.activeSession = null
    if (this.shuttingDown || !this.child || !this.workerReady) return
    await this.sendWorkerRequest(this.child, { type: 'sessionClose' }, 10000)
  }

  async applyCommand(
    command: EditorCommand | string,
    baseRevision?: number,
    media?: Record<string, string>,
  ): Promise<SessionDelta> {
    const commandJson = typeof command === 'string' ? command : JSON.stringify(command)
    if (this.activeSession && media && Object.keys(media).length > 0) {
      this.activeSession.media = { ...this.activeSession.media, ...media }
    }
    const res = await this.request(
      { type: 'applyCommand', commandJson, baseRevision, media, sessionEpoch: this.sessionEpoch },
      15000,
    )
    return res.delta as SessionDelta
  }

  async undo(compositionId?: string): Promise<SessionDelta> {
    const res = await this.request({ type: 'undo', compositionId, sessionEpoch: this.sessionEpoch }, 15000)
    return res.delta as SessionDelta
  }

  async redo(compositionId?: string): Promise<SessionDelta> {
    const res = await this.request({ type: 'redo', compositionId, sessionEpoch: this.sessionEpoch }, 15000)
    return res.delta as SessionDelta
  }

  async revision(): Promise<number> {
    if (this.shuttingDown || !this.child || !this.workerReady) {
      return 0
    }
    const res = await this.sendWorkerRequest(this.child, { type: 'revision' }, 5000)
    return Number(res.revision ?? 0)
  }

  async projectJson(): Promise<string> {
    const res = await this.request({ type: 'projectJson' }, 15000)
    return String(res.projectJson ?? '')
  }

  async sessionSnapshot(compositionId?: string): Promise<SessionSnapshot> {
    const res = await this.request({ type: 'sessionSnapshot', compositionId }, 15000)
    return {
      revision: Number(res.revision ?? 0),
      projectJson: String(res.projectJson ?? ''),
      undoDepth: Number(res.undoDepth ?? 0),
      redoDepth: Number(res.redoDepth ?? 0),
    }
  }

  /** An expression or template question for the session (JSON request, JSON answer). */
  async queryExpression(request: string): Promise<string> {
    const res = await this.request({ type: 'queryExpression', request }, 15000)
    return String(res.answer ?? 'null')
  }

  async saveProject(
    destination: string,
    uiMetadataJson?: string,
    expectedBaseRevision?: number,
  ): Promise<number> {
    const res = await this.request(
      {
        type: 'saveProject',
        destination,
        uiMetadataJson,
        ...(typeof expectedBaseRevision === 'number' ? { expectedBaseRevision } : {}),
      },
      15000,
    )
    if (this.activeSession) {
      const updatedJson =
        typeof res.projectJson === 'string' && res.projectJson.length > 0
          ? res.projectJson
          : this.activeSession.projectJson
      this.activeSession = {
        ...this.activeSession,
        savedProjectPath: destination,
        projectJson: updatedJson,
      }
    }
    return Number(res.revision ?? 0)
  }

  async writeProjectJsonChecked(
    destination: string,
    projectJson: string,
    expectedBaseRevision?: number,
  ): Promise<number> {
    const res = await this.request(
      {
        type: 'writeProjectJsonChecked',
        destination,
        projectJson,
        ...(typeof expectedBaseRevision === 'number' ? { expectedBaseRevision } : {}),
      },
      15000,
    )
    return Number(res.revision ?? 0)
  }

  async openWithJournal(
    projectJson: string,
    journalPath: string,
    media?: Record<string, string>,
  ): Promise<number> {
    this.sessionEpoch += 1
    const clonedMedia = media ? { ...media } : undefined
    const candidate = { journalPath, projectJson, media: clonedMedia }
    this.activeSession = candidate
    try {
      const res = await this.request({ type: 'openWithJournal', projectJson, journalPath, media: clonedMedia }, 15000)
      return Number(res.revision ?? 0)
    } catch (err) {
      // Only a genuine refusal clears activeSession; on timeout/crash keep it so recovery can restore it.
      if (err instanceof EngineRefusalError && this.activeSession === candidate) {
        this.activeSession = null
      }
      throw err
    }
  }

  async checkJournal(journalPath: string): Promise<JournalStatus> {
    const res = await this.request({ type: 'checkJournal', journalPath }, 10000)
    return res.status as JournalStatus
  }

  async recoverJournalSnapshot(journalPath: string): Promise<string> {
    const res = await this.request({ type: 'recoverJournalSnapshot', journalPath }, 15000)
    return String(res.projectJson ?? '')
  }

  async recoverJournal(journalPath: string, media?: Record<string, string>): Promise<number> {
    this.sessionEpoch += 1
    const clonedMedia = media ? { ...media } : undefined
    const res = await this.request({ type: 'recoverJournal', journalPath, media: clonedMedia }, 15000)
    const rev = Number(res.revision ?? 0)
    const recoveredJson = typeof res.projectJson === 'string' ? res.projectJson : ''
    this.activeSession = {
      journalPath,
      projectJson: recoveredJson || (this.activeSession?.projectJson ?? ''),
      media: clonedMedia,
    }
    return rev
  }

  async discardJournal(journalPath: string): Promise<boolean> {
    if (this.activeSession?.journalPath === journalPath) {
      this.sessionEpoch += 1
      this.activeSession = null
    }
    const res = await this.request({ type: 'discardJournal', journalPath }, 10000)
    return Boolean(res.removed)
  }

  // -------------------------------------------------------------------------
  // Native Render Queue, Shot Match, Audio/OFX/Wasm Plugins, Interchange,
  // Multicam, Tracking & Roto N-API Bridges
  // -------------------------------------------------------------------------

  async renderQueueSnapshot(): Promise<NativeRenderQueueSnapshot> {
    const res = await this.request(
      { type: 'renderQueueSnapshot', storePath: this.options.renderQueueStorePath },
      15000,
    )
    return res.snapshot as NativeRenderQueueSnapshot
  }

  async renderQueueEnqueue(spec: NativeRenderQueueJobSpec): Promise<NativeRenderQueueJob> {
    const res = await this.request(
      { type: 'renderQueueEnqueue', storePath: this.options.renderQueueStorePath, spec },
      30000,
    )
    return res.job as NativeRenderQueueJob
  }

  async renderQueueRemove(jobId: string): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueRemove', storePath: this.options.renderQueueStorePath, jobId },
      10000,
    )
    return Boolean(res.removed)
  }

  async renderQueueReorder(jobId: string, newIndex: number): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueReorder', storePath: this.options.renderQueueStorePath, jobId, newIndex },
      10000,
    )
    return Boolean(res.reordered)
  }

  async renderQueueMoveJob(jobId: string, delta: number): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueMoveJob', storePath: this.options.renderQueueStorePath, jobId, delta },
      10000,
    )
    return Boolean(res.moved)
  }

  async renderQueueSetPaused(paused: boolean): Promise<void> {
    await this.request(
      { type: 'renderQueueSetPaused', storePath: this.options.renderQueueStorePath, paused },
      10000,
    )
  }

  async renderQueueCancel(jobId: string): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueCancel', storePath: this.options.renderQueueStorePath, jobId },
      10000,
    )
    return Boolean(res.cancelled)
  }

  async renderQueueRetry(jobId: string): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueRetry', storePath: this.options.renderQueueStorePath, jobId },
      10000,
    )
    return Boolean(res.retried)
  }

  async renderQueueClearCompleted(): Promise<number> {
    const res = await this.request(
      { type: 'renderQueueClearCompleted', storePath: this.options.renderQueueStorePath },
      10000,
    )
    return Number(res.cleared ?? 0)
  }

  async renderQueueClearAll(): Promise<number> {
    const res = await this.request(
      { type: 'renderQueueClearAll', storePath: this.options.renderQueueStorePath },
      10000,
    )
    return Number(res.cleared ?? 0)
  }

  async computeShotColorMatch(
    sourceRgba: Uint8Array,
    referenceRgba: Uint8Array,
  ): Promise<ShotColorMatchResult> {
    const res = await this.request({ type: 'computeShotColorMatch', sourceRgba, referenceRgba }, 30000)
    return res.result as ShotColorMatchResult
  }

  async audioPluginDefaultSearchPaths(): Promise<readonly string[]> {
    const res = await this.request({ type: 'audioPluginDefaultSearchPaths' }, 10000)
    return Array.isArray(res.paths) ? (res.paths as string[]) : []
  }

  async scanAudioPlugins(options?: AudioPluginScanOptions): Promise<AudioPluginScanReport> {
    const res = await this.request(
      {
        type: 'scanAudioPlugins',
        extraDirs: options?.extraDirs ? [...options.extraDirs] : undefined,
        includeDefaults: options?.includeDefaults,
        outOfProcess: options?.outOfProcess,
      },
      120000,
    )
    return res.report as AudioPluginScanReport
  }

  async probeAudioPlugin(
    pluginPath: string,
    options?: AudioPluginProbeOptions,
  ): Promise<readonly AudioPluginDescriptor[]> {
    const res = await this.request(
      {
        type: 'probeAudioPlugin',
        path: pluginPath,
        format: options?.format,
        outOfProcess: options?.outOfProcess,
      },
      30000,
    )
    return Array.isArray(res.plugins) ? (res.plugins as AudioPluginDescriptor[]) : []
  }

  async computeAudioPdc(strips: readonly PdcStripInput[]): Promise<PdcPlan> {
    const res = await this.request({ type: 'computeAudioPdc', strips: [...strips] }, 10000)
    return res.plan as PdcPlan
  }

  async audioPluginOpenWindow(params: {
    readonly stripId: string
    readonly slotId: string
    readonly pluginName: string
    readonly platform: string
    readonly handle: string
    readonly width?: number
    readonly height?: number
    readonly resizable?: boolean
  }): Promise<{ width: number; height: number; resizable: boolean }> {
    const res = await this.request({ type: 'audioPluginOpenWindow', ...params }, 15000)
    const rec = (res.record ?? {}) as Record<string, unknown>
    return {
      width: Number(rec.width ?? params.width ?? 800),
      height: Number(rec.height ?? params.height ?? 520),
      resizable: Boolean(rec.resizable ?? params.resizable ?? true),
    }
  }

  async audioPluginResizeWindow(params: {
    readonly stripId: string
    readonly slotId: string
    readonly width: number
    readonly height: number
  }): Promise<void> {
    await this.request({ type: 'audioPluginResizeWindow', ...params }, 10000)
  }

  async audioPluginCloseWindow(params: { readonly stripId: string; readonly slotId: string }): Promise<boolean> {
    const res = await this.request({ type: 'audioPluginCloseWindow', ...params }, 10000)
    return Boolean(res.closed)
  }

  async audioPluginListWindows(): Promise<readonly Record<string, unknown>[]> {
    const res = await this.request({ type: 'audioPluginListWindows' }, 10000)
    return Array.isArray(res.windows) ? (res.windows as Record<string, unknown>[]) : []
  }

  async scanOfxPlugins(options?: OfxScanOptions): Promise<OfxScanReportInfo> {
    const res = await this.request(
      {
        type: 'scanOfxPlugins',
        extraDirs: options?.extraDirs ? [...options.extraDirs] : undefined,
        includeDefaults: options?.includeDefaults,
        outOfProcess: options?.outOfProcess,
      },
      120000,
    )
    return res.report as OfxScanReportInfo
  }

  async listOfxPlugins(): Promise<readonly OfxPluginDescriptorInfo[]> {
    const res = await this.request({ type: 'listOfxPlugins' }, 15000)
    return Array.isArray(res.plugins) ? (res.plugins as OfxPluginDescriptorInfo[]) : []
  }

  async getOfxPluginParams(
    pluginId: string,
    bundlePath?: string,
  ): Promise<readonly OfxParamDescriptorInfo[]> {
    const res = await this.request({ type: 'getOfxPluginParams', pluginId, bundlePath }, 30000)
    return Array.isArray(res.params) ? (res.params as OfxParamDescriptorInfo[]) : []
  }

  async reloadOfxPlugin(instanceId: string): Promise<OfxReloadResult> {
    const res = await this.request({ type: 'reloadOfxPlugin', instanceId }, 15000)
    return res.result as OfxReloadResult
  }

  async ofxCrashEvents(drain?: boolean): Promise<readonly OfxCrashEventInfo[]> {
    const res = await this.request({ type: 'ofxCrashEvents', drain }, 10000)
    return Array.isArray(res.events) ? (res.events as OfxCrashEventInfo[]) : []
  }

  async validateWasmPlugin(
    wasmPath: string,
    options?: WasmValidateOptions,
  ): Promise<WasmPluginDescriptorInfo> {
    const res = await this.request(
      {
        type: 'validateWasmPlugin',
        wasmPath,
        register: options?.register,
        maxMemoryBytes: options?.maxMemoryBytes,
        maxFuelPerFrame: options?.maxFuelPerFrame,
      },
      30000,
    )
    return res.plugin as WasmPluginDescriptorInfo
  }

  async listWasmPlugins(): Promise<readonly WasmPluginDescriptorInfo[]> {
    const res = await this.request({ type: 'listWasmPlugins' }, 15000)
    return Array.isArray(res.plugins) ? (res.plugins as WasmPluginDescriptorInfo[]) : []
  }

  async importAeBridgeJson(
    aeBridgeJson: string,
    projectNameOverride?: string,
  ): Promise<AeBridgeImportResult> {
    const res = await this.request({ type: 'importAeBridgeJson', aeBridgeJson, projectNameOverride }, 60000)
    return res.result as AeBridgeImportResult
  }

  async interchangeExport(
    projectJson: string,
    format: string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeExportResult> {
    const res = await this.request({ type: 'interchangeExport', projectJson, format, options }, 60000)
    const raw = res.result as { format: string; bytes: Uint8Array | Buffer | number[]; warnings: InterchangeWarningInfo[] }
    const bytes =
      raw.bytes instanceof Uint8Array
        ? raw.bytes
        : new Uint8Array(raw.bytes)
    return { format: raw.format, bytes, warnings: raw.warnings ?? [] }
  }

  async interchangeImport(
    bytes: Uint8Array,
    format: string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeImportResult> {
    const res = await this.request({ type: 'interchangeImport', bytes, format, options }, 60000)
    return res.result as InterchangeImportResult
  }

  async interchangeExportFile(
    projectJson: string,
    outPath: string,
    format?: string,
    options?: InterchangeOptionsInfo,
  ): Promise<readonly InterchangeWarningInfo[]> {
    const res = await this.request(
      { type: 'interchangeExportFile', projectJson, outPath, format, options },
      60000,
    )
    return Array.isArray(res.warnings) ? (res.warnings as InterchangeWarningInfo[]) : []
  }

  async interchangeImportFile(
    inPath: string,
    format?: string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeImportResult> {
    const res = await this.request({ type: 'interchangeImportFile', inPath, format, options }, 60000)
    return res.result as InterchangeImportResult
  }

  async syncMulticamAudio(request: SyncMulticamAudioRequest): Promise<MulticamSyncResult> {
    const res = await this.request(
      { type: 'syncMulticamAudio', requestJson: JSON.stringify(request) },
      180000,
    )
    return res.result as MulticamSyncResult
  }

  async syncMulticamTimecode(request: SyncMulticamTimecodeRequest): Promise<MulticamSyncResult> {
    const res = await this.request(
      { type: 'syncMulticamTimecode', requestJson: JSON.stringify(request) },
      30000,
    )
    return res.result as MulticamSyncResult
  }

  async multicamGridHitTest(layout: string, nx: number, ny: number): Promise<number | null> {
    const res = await this.request({ type: 'multicamGridHitTest', layout, nx, ny }, 10000)
    return typeof res.angle === 'number' ? res.angle : null
  }

  async trackPoint(request: TrackPointRequest): Promise<PointTrackCurve | TwoPointTrackCurve> {
    const res = await this.request({ type: 'trackPoint', requestJson: JSON.stringify(request) }, 600000)
    return res.curve as PointTrackCurve | TwoPointTrackCurve
  }

  async trackPlanar(request: TrackPlanarRequest): Promise<PlanarTrackCurve> {
    const res = await this.request({ type: 'trackPlanar', requestJson: JSON.stringify(request) }, 600000)
    return res.curve as PlanarTrackCurve
  }

  async trackMask(request: TrackMaskRequest): Promise<MaskTrackCurve> {
    const res = await this.request({ type: 'trackMask', requestJson: JSON.stringify(request) }, 600000)
    return res.curve as MaskTrackCurve
  }

  async solveCameraTrack(request: SolveCameraTrackRequest): Promise<CameraSolveResult> {
    const res = await this.request({ type: 'solveCameraTrack', requestJson: JSON.stringify(request) }, 600000)
    return res.result as CameraSolveResult
  }

  async computeGroundPlane(
    request: ComputeGroundPlaneRequest,
  ): Promise<GroundPlaneAlignment | GroundPlaneFit> {
    const res = await this.request({ type: 'computeGroundPlane', requestJson: JSON.stringify(request) }, 60000)
    return res.result as GroundPlaneAlignment | GroundPlaneFit
  }

  async rotoModelStatus(modelsRoot: string): Promise<RotoModelStatus> {
    const res = await this.request({ type: 'rotoModelStatus', modelsRoot }, 15000)
    return res.status as RotoModelStatus
  }

  async rotoInstallModelPart(modelsRoot: string, fileName: string): Promise<void> {
    await this.request({ type: 'rotoInstallModelPart', modelsRoot, fileName }, 120000)
  }

  async rotoRemoveModel(modelsRoot: string): Promise<boolean> {
    const res = await this.request({ type: 'rotoRemoveModel', modelsRoot }, 30000)
    return Boolean(res.removed)
  }

  async rotoPromptHash(promptsJson: string): Promise<string> {
    const res = await this.request({ type: 'rotoPromptHash', promptsJson }, 10000)
    return String(res.hash ?? '')
  }

  async rotoCapabilities(): Promise<RotoCapabilities> {
    const res = await this.request({ type: 'rotoCapabilities' }, 10000)
    return res.capabilities as RotoCapabilities
  }

  async attachViewport(
    viewportKey: ViewportKey,
    width: number,
    height: number,
    ring?: number,
  ): Promise<ViewportAttachment> {
    if (!isViewportKey(viewportKey)) {
      throw new Error(`unknown viewport key: ${viewportKey}`)
    }
    const res = await this.request({ type: 'attachViewport', viewportKey, width, height, ring }, 15000)
    const viewport = res.viewport as ViewportAttachment
    this.setViewportTable(viewport)
    return viewport
  }

  async detachViewport(viewportKey: ViewportKey): Promise<boolean> {
    if (!isViewportKey(viewportKey)) {
      throw new Error(`unknown viewport key: ${viewportKey}`)
    }
    const res = await this.request({ type: 'detachViewport', viewportKey }, 10000)
    const detached = Boolean(res.detached)
    const prev = this.viewportTables.get(viewportKey)
    if (prev) {
      prev.table.clear()
      this.viewportTables.delete(viewportKey)
    }
    return detached
  }

  async listViewports(): Promise<readonly ViewportAttachment[]> {
    if (this.shuttingDown || this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) {
      return []
    }
    const res = await this.sendWorkerRequest(this.child, { type: 'listViewports' }, 5000)
    return (res.viewports as ViewportAttachment[]) ?? []
  }

  async collectDiagnostics(): Promise<Record<string, unknown>> {
    const now = absNow()
    const stuckSlots: Array<{ slot: number; n: number; request: number; ageMs: number }> = []
    for (const entry of this.inFlightSlots.values()) {
      const ageMs = Math.round(now - entry.sentAt)
      if (ageMs > 1500) {
        stuckSlots.push({ slot: entry.slot, n: entry.n, request: entry.request, ageMs })
        if (stuckSlots.length >= 8) break
      }
    }
    const main: Record<string, unknown> = {
      activeOpenGeneration: this.activeOpenGeneration,
      openInFlight: this.openInFlight,
      lastRequest: this.lastRequest,
      lastSeekFrame: this.lastSeekFrame,
      inFlightCount: this.inFlightSlots.size,
      stuckSlots,
      lastFrameN: this.lastFrameN,
      lastFrameRequest: this.lastFrameRequest,
      lastFrameRevision: this.lastFrameRevision,
      lastFrameAgeMs: this.lastFrameAt !== null ? Math.round(now - this.lastFrameAt) : null,
      framesDelivered: this.framesDelivered,
      framesDroppedStaleReq: this.framesDroppedStaleReq,
      framesDroppedStaleGen: this.framesDroppedStaleGen,
      framesDroppedNoTarget: this.framesDroppedNoTarget,
      framesSendErrors: this.framesSendErrors,
    }
    this.framesDelivered = 0
    this.framesDroppedStaleReq = 0
    this.framesDroppedStaleGen = 0
    this.framesDroppedNoTarget = 0
    this.framesSendErrors = 0
    const viewers: Record<string, unknown> = {}
    for (const [key, record] of this.viewers) {
      let inFlight = 0
      for (const out of this.viewerSlotsOut.values()) if (out.viewportKey === key) inFlight += 1
      viewers[key] = {
        generation: record.generation,
        mediaId: record.spec.mediaId,
        openMs: record.info?.openMs ?? null,
        framesDelivered: record.framesDelivered,
        framesTotal: record.framesTotal,
        framesDroppedStale: record.framesDroppedStale,
        framesDroppedStaleGen: record.framesDroppedStaleGen,
        inFlight,
        position: record.position,
      }
      record.framesDelivered = 0
      record.framesDroppedStale = 0
      record.framesDroppedStaleGen = 0
    }
    main.viewers = viewers

    let worker: Record<string, unknown> | null = null
    let workerDiagError: string | undefined
    if (this.child && this.workerReady) {
      try {
        const res = await this.sendWorkerRequest(this.child, { type: 'diag' }, 800)
        worker = (res.diag as Record<string, unknown>) ?? null
      } catch (err) {
        workerDiagError = err instanceof Error ? err.message : String(err)
      }
    }
    return workerDiagError ? { main, worker, workerDiagError } : { main, worker }
  }

  /**
   * Gives every frame still out with Chromium back to the engine. Called when Chromium's GPU process is gone: the
   * textures it had imported have no reader left, and Electron never reports their release, so without this the
   * engine waits on those slots for ever and the viewer stays black. Returns how many slots went back.
   */
  releaseFramesHeldByGpuProcess(): number {
    const held = [...this.inFlightSlots.values()].map((entry) => entry.release)
    held.push(...this.scopeSlotsOut.values())
    held.push(...[...this.viewerSlotsOut.values()].map((out) => out.release))
    for (const release of held) release()
    return held.length
  }

  private forgetSlotsOut(): void {
    this.inFlightSlots.clear()
    this.scopeSlotsOut.clear()
  }

  abortForTest(): void {
    this.post({ type: 'abort' })
  }

  async waitRecovery(): Promise<void> {
    while (this.recovering || this.reopeningViewers) await (this.recovering ?? this.reopeningViewers)
  }

  async closeAndShutdown(): Promise<EngineCounts> {
    this.shuttingDown = true
    this.forgetSlotsOut()
    this.cancelBackoff?.()
    if (this.pendingOpen) {
      const cancelled = this.pendingOpen
      this.pendingOpen = null
      for (const w of cancelled.waiters) w.reject(new Error('EngineHost is shutting down'))
    }
    let counts: EngineCounts = { threads: 0, decoders: 0, leases: 0 }
    const child = this.child
    if (child) {
      if (this.workerReady) {
        try {
          const res = await this.sendWorkerRequest(child, { type: 'close', viewers: true }, 10000)
          if (res.closedReport) this.options.onClosedReport?.(res.closedReport as EngineClosedReport)
          if (Array.isArray(res.viewerReports) && res.viewerReports.length > 0) {
            this.options.onDiag?.('engine', 'viewer.close', { shutdown: true, closedReports: res.viewerReports })
          }
          counts = (res.counts as EngineCounts) ?? counts
        } catch {}
      } else {
        this.abortStartup?.(new Error('EngineHost is shutting down'))
      }
      try {
        child.kill()
      } catch {}
      if (this.child === child) {
        this.child = null
        this.childPid = 0
        this.readyPromise = null
        this.workerReady = false
        this.activeOpenGeneration = 0
        this.activeInfo = null
      }
    }
    for (const entry of this.pending.values()) {
      entry.reject(new Error('EngineHost is shutting down'))
    }
    this.pending.clear()
    this.clearViewportTables()
    this.dropViewerSurfaces()
    this.viewers.clear()
    return counts
  }
}
