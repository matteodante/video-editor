import type { WebFrameMain } from 'electron'
import type {
  MediaViewerInfo,
  MediaViewerSpec,
  MediaViewerTelemetry,
  NativeRenderQueueSnapshot,
  RamCacheStatus,
  SessionDelta,
  SessionRecoveredEvent,
} from '@editor/host-bridge'
import fs from 'node:fs'
import path from 'node:path'

export const SURFACE_TABLE_ADDON_FILENAME = 'editor_surface_table.node'

/**
 * Resolves the minimal `SurfaceTable` native addon for the Electron main process so main never
 * has to `dlopen` the full 50–66 MB engine addon (wgpu/FFmpeg/OCIO/ONNX/Vello). Falls back to
 * `addonPath` when the split surface addon is absent (e.g. unit tests or older local builds).
 */
export function resolveSurfaceAddonPath(
  addonPath: string,
  explicitSurfaceAddonPath?: string,
  options?: {
    env?: NodeJS.ProcessEnv
    platform?: NodeJS.Platform
    existsSync?: (p: string) => boolean
  },
): string {
  const platform = options?.platform ?? process.platform
  const pathApi = platform === 'win32' ? path.win32 : path.posix
  const env = options?.env ?? process.env
  const fileExists = options?.existsSync ?? fs.existsSync
  const candidates = [
    explicitSurfaceAddonPath?.trim(),
    env.EDITOR_SURFACE_ADDON?.trim(),
    pathApi.join(pathApi.dirname(addonPath), SURFACE_TABLE_ADDON_FILENAME),
  ].filter((p): p is string => Boolean(p && p.length > 0))
  for (const candidate of candidates) {
    if (fileExists(candidate)) return candidate
  }
  return addonPath
}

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
  // Keep the verified FFmpeg directory ahead of the CLI's duplicate DLLs,
  // even when a launcher already put one (or both) of them on PATH.
  const runtimeKeys = new Set(runtimeDirs.map((dir) => dir.toLowerCase()))
  const rest = currentEntries.filter((entry) => !runtimeKeys.has(entry.toLowerCase()))
  env[pathKey] = [...runtimeDirs, ...rest].join(';')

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
  projectWidth?: number | null
  projectHeight?: number | null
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
  /** Optional minimal N-API addon exporting `SurfaceTable` for Electron main (falls back to `addonPath`). */
  surfaceAddonPath?: string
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
  recoveryTimeoutMs?: number
  /** Timeout for opening a media viewer before reaping any late worker handle (default 30_000 ms). */
  viewerOpenTimeoutMs?: number
  /** Presenter slots per media viewer (default 4). */
  viewerRing?: number
  /** Frames a media viewer's presenter queues before it starts a play (default 2, never above the ring). */
  viewerPreroll?: number
}

export interface NativeSurfaceTable {
  handleFor(slot: number): Buffer
  clear(): void
}

export interface MainAddon {
  SurfaceTable: new (surfaceIds: number[], ownerPid?: number) => NativeSurfaceTable
}

export interface SnapshotRecord {
  text: string
  revision: number
  media?: Record<string, string>
}

export interface PatchRecord {
  text: string
  revision: number
  media?: Record<string, string>
}

export interface PendingOpenEntry {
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
export interface ViewerRecord {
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

export function silentViewerTelemetry(): MediaViewerTelemetry {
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

export const absNow = () => performance.timeOrigin + performance.now()
export const DEFAULT_STARTUP_TIMEOUT_MS = 15_000
export const DEFAULT_VIEWER_OPEN_TIMEOUT_MS = 30_000
export const DEFAULT_VIEWER_RING = 4
export const DEFAULT_VIEWER_PREROLL = 2
export const STABLE_WORKER_MS = 10_000

export interface SubtitleCueInfo {
  readonly start: number
  readonly end: number
  readonly text: string
}

/** One downloadable local-inference model, as the engine's model store reports it. */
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
