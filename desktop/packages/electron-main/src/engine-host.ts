/**
 * Electron main-process supervisor for the isolated Rust engine `utilityProcess` (D23, Gate A3b).
 *
 * Runs zero `wgpu`, Metal, DX12 or FFmpeg code in Electron's main process: holds only `SurfaceTable` (looked up once
 * per ring open/resize) and forwards frame slot handles to the window through `sendEngineFrame`. If the engine process
 * crashes natively (`SIGABRT`/`SIGSEGV`), the main process and window stay alive; `EngineHost` drops the old
 * `SurfaceTable`, spawns a fresh `utilityProcess`, and automatically replays the last opened project and playhead.
 */
import { utilityProcess, type UtilityProcess, type WebFrameMain } from 'electron'
import type { RamCacheStatus } from '@editor/host-bridge'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { sendEngineFrame } from './frames'

const WINDOWS_RUNTIME_DLLS = ['avcodec-63.dll', 'dxcompiler.dll'] as const

/**
 * Ensures the packaged Windows runtime directories (the app folder and `resources/app/bin/`)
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
  /** Absolute path to the bundled `engine-worker.cjs` script. */
  workerScript: string
  /** Absolute path to the native `.node` addon (loaded in the worker; main process loads only `SurfaceTable`). */
  addonPath: string
  /** Target renderer main frame for `sharedTexture.sendSharedTexture`. */
  getTargetFrame: () => WebFrameMain | null
  /** Called for each delivered frame (timing diagnostics). */
  onFrameDelivered?: (timing: EngineFrameTiming) => void
  /** Called when a non-request command fails inside the worker. */
  onCommandError?: (what: string, message: string) => void
  /** Called when `sendEngineFrame` rejects. */
  onSendError?: () => void
  /** Called when an engine playback finishes and reports its stats. */
  onClosedReport?: (report: EngineClosedReport) => void
  /** Called when the engine process crashes unexpectedly (before automatic restart). */
  onCrash?: (info: { pid: number; exitCode: number }) => void
  /** Called once the engine has restarted and reopened after a crash. */
  onRecovered?: (info: { pid: number; recoveryMs: number }) => void
  /** Called periodically with normalized `0.0..=1.0` progress while generating a hardware proxy. */
  onProxyProgress?: (mediaId: string, progress: number) => void
  /** Called when the native RAM Preview cache status or active range changes. */
  onCacheStatus?: (status: RamCacheStatus) => void
  /** Structured live diagnostic events from engine host, worker stderr, and Rust playback. */
  onDiag?: (
    source: 'engine' | 'worker' | 'rust',
    event: string,
    data?: Record<string, unknown>,
    level?: 'info' | 'warn' | 'error',
  ) => void
  /** Maximum consecutive automatic restarts before giving up (default 3, prevents crash loops). */
  maxRestarts?: number
  /** Base backoff delay in ms before spawning a replacement worker (default 250). */
  restartBackoffMs?: number
  /** Maximum time in ms to wait for worker startup `'ready'` message (default 15000). */
  startupTimeoutMs?: number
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

const absNow = () => performance.timeOrigin + performance.now()
const DEFAULT_STARTUP_TIMEOUT_MS = 15_000
// a worker's frames clear its crash count only once it has stayed up this long: one that fails again right after
// its first frame (a device lost at every start) runs out of restarts instead of restarting without end
const STABLE_WORKER_MS = 10_000

export class EngineHost {
  private readonly options: EngineHostOptions
  private readonly SurfaceTableCtor: MainAddon['SurfaceTable']
  private child: UtilityProcess | null = null
  private childPid = 0
  private readyPromise: Promise<void> | null = null
  private workerReady = false
  private abortStartup: ((err: Error) => void) | null = null
  private nextId = 1
  private pending = new Map<number, { resolve: (value: Record<string, unknown>) => void; reject: (error: Error) => void }>()
  private table: NativeSurfaceTable | null = null
  private scopeTable: NativeSurfaceTable | null = null
  private activeOpenGeneration = 0
  private activeInfo: EnginePlaybackInfo | null = null
  private lastOpen: EngineOpenParams | null = null
  private lastSnapshot: SnapshotRecord | null = null
  private snapshotVersion = 0
  private patchesSinceSnapshot: PatchRecord[] = []
  private openInFlight = false
  private openLoopPromise: Promise<void> | null = null
  /** Counts `open` calls, so a `close` knows whether a newer open came while it waited. */
  private openCalls = 0
  private pendingOpen: PendingOpenEntry | null = null
  private lastScopeConfig: { enabled: boolean; mode: string; intensity?: number } | null = null
  private lastMonitor: { volume: number; muted: boolean } | null = null
  private lastSeekFrame = 0
  private lastRequest = 0
  private shuttingDown = false
  private recovering: Promise<void> | null = null
  private cancelBackoff: (() => void) | null = null
  private consecutiveCrashes = 0
  private workerReadyAt = 0
  private lastProxies: Record<string, string> = {}
  private inFlightSlots = new Map<
    string,
    { openGen: number; slot: number; generation: number; n: number; request: number; sentAt: number; release: () => void }
  >()
  /** The scope pictures out with Chromium, each with its release: a GPU-process exit gives them back too. */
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

  /**
   * Starts the worker now instead of at the first request, so the shaders it compiles at start are ready, or nearly,
   * when the first project opens. A worker that fails to start is reported here and started again by that request.
   */
  start(): void {
    this.spawn().catch((err: unknown) => {
      if (this.shuttingDown) return
      this.options.onCommandError?.('start', err instanceof Error ? err.message : String(err))
    })
  }

  private async spawn(fromRecovery = false): Promise<void> {
    if (this.shuttingDown) {
      throw new Error('EngineHost is shutting down')
    }
    if (!fromRecovery && this.recovering) {
      await this.recovering
      if (this.shuttingDown) {
        throw new Error('EngineHost is shutting down')
      }
    }
    if (this.readyPromise && this.child) return this.readyPromise

    const startupTimeoutMs = Math.max(1, this.options.startupTimeoutMs ?? DEFAULT_STARTUP_TIMEOUT_MS)
    const child = utilityProcess.fork(this.options.workerScript, [], {
      env: { ...process.env, EDITOR_ENGINE_ADDON: this.options.addonPath },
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
        failStartup(new Error(`engine worker timed out starting up after ${startupTimeoutMs}ms`))
      }, startupTimeoutMs)

      child.on('message', (raw: unknown) => {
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
        if (msg.type === 'commandError') {
          this.options.onCommandError?.(String(msg.what ?? 'command'), String(msg.message ?? 'unknown error'))
          return
        }
        if (typeof msg.id === 'number' && this.pending.has(msg.id)) {
          const entry = this.pending.get(msg.id)!
          this.pending.delete(msg.id)
          if (msg.type === 'error') entry.reject(new Error(String(msg.message ?? 'engine error')))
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
        if (this.table) {
          this.table.clear()
          this.table = null
        }
        if (this.scopeTable) {
          this.scopeTable.clear()
          this.scopeTable = null
        }
        for (const entry of this.pending.values()) entry.reject(new Error(`engine worker exited (${code})`))
        this.pending.clear()
        if (!ready) {
          // Never auto-restart a worker that failed before becoming ready (prevents fork loops).
          if (!settled) {
            settled = true
            reject(new Error(`engine worker exited before ready (${code})`))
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
            // a crash during this recovery's reopen started a newer recovery: that one stays the one to wait for
            if (this.recovering === recovery) this.recovering = null
          })
          this.recovering = recovery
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
        this.seek(this.lastSeekFrame, this.lastRequest || undefined)
      } else {
        await this.spawn(true)
      }
      const recoveryMs = absNow() - started
      this.options.onRecovered?.({ pid: this.childPid, recoveryMs })
      this.options.onDiag?.('worker', 'worker.recovered', { pid: this.childPid, recoveryMs: Math.round(recoveryMs) })
    } catch (error) {
      this.options.onCommandError?.('recover', error instanceof Error ? error.message : String(error))
    }
  }

  private handleFrame(msg: Record<string, unknown>): void {
    const openGen = Number(msg.openGeneration)
    const slot = Number(msg.slot)
    const generation = Number(msg.generation)
    const request = Number(msg.request)
    const n = Number(msg.n)
    if (openGen !== this.activeOpenGeneration || !this.table || !this.activeInfo) {
      this.framesDroppedStaleGen += 1
      this.options.onDiag?.('engine', 'frame.drop', {
        reason: 'staleGen',
        n,
        slot,
        request,
        msgOpenGen: openGen,
        activeOpenGen: this.activeOpenGeneration,
      })
      return
    }
    if (Number.isFinite(request) && this.lastRequest > 0 && request < this.lastRequest) {
      this.framesDroppedStaleReq += 1
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
      return
    }
    const target = this.options.getTargetFrame()
    if (!target) {
      this.framesDroppedNoTarget += 1
      this.options.onDiag?.('engine', 'frame.drop', { reason: 'noTarget', n, slot, request }, 'warn')
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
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
    this.options.onFrameDelivered?.({
      n,
      request,
      revision,
      at: receivedAt,
      ready: readyAt,
      ipcHopMs,
    })
    let handle: Buffer
    try {
      handle = this.table.handleFor(slot)
    } catch {
      this.options.onDiag?.('engine', 'frame.drop', { reason: 'handleForErr', n, slot, request }, 'error')
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
      return
    }
    this.framesDelivered += 1
    this.lastFrameN = n
    this.lastFrameRequest = request
    this.lastFrameRevision = revision
    this.lastFrameAt = receivedAt
    const slotKey = `${openGen}:${slot}:${generation}`
    let releaseSent = false
    // the release goes only to the worker that drew the frame: a worker started after a crash counts its opens from 1
    // again, so the same open, slot and generation can name one of its own frames still out with Chromium
    const worker = this.child
    const sendRelease = () => {
      if (releaseSent) return
      releaseSent = true
      if (this.inFlightSlots.get(slotKey)?.release === sendRelease) this.inFlightSlots.delete(slotKey)
      if (this.child === worker) this.post({ type: 'release', openGeneration: openGen, slot, generation })
    }
    this.inFlightSlots.set(slotKey, { openGen, slot, generation, n, request, sentAt: receivedAt, release: sendRelease })
    sendEngineFrame(
      target,
      {
        n,
        tick: Number(msg.tick),
        revision,
        request,
        fromCache: Boolean(msg.fromCache),
        handle: Uint8Array.from(handle),
        width: this.activeInfo.width,
        height: this.activeInfo.height,
        pixelFormat: this.activeInfo.pixelFormat,
      },
      sendRelease,
    ).catch(() => {
      this.framesSendErrors += 1
      this.options.onDiag?.('engine', 'frame.drop', { reason: 'sendErr', n, slot, request }, 'error')
      this.options.onSendError?.()
      sendRelease()
    })
  }

  private handleScopeFrame(msg: Record<string, unknown>): void {
    const openGen = Number(msg.openGeneration)
    if (openGen !== this.activeOpenGeneration || !this.scopeTable) return
    const slot = Number(msg.slot)
    const generation = Number(msg.generation)
    const target = this.options.getTargetFrame()
    if (!target) {
      this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
      return
    }
    let handle: Buffer
    try {
      handle = this.scopeTable.handleFor(slot)
    } catch {
      this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
      return
    }
    const slotKey = `${openGen}:${slot}:${generation}`
    let releaseSent = false
    // only to the worker that drew it, as for a frame (handleFrame)
    const worker = this.child
    const sendReleaseScope = () => {
      if (releaseSent) return
      releaseSent = true
      if (this.scopeSlotsOut.get(slotKey) === sendReleaseScope) this.scopeSlotsOut.delete(slotKey)
      if (this.child === worker) this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
    }
    this.scopeSlotsOut.set(slotKey, sendReleaseScope)
    sendEngineFrame(
      target,
      {
        stream: 'scopes',
        mode: String(msg.mode ?? 'parade'),
        n: 0,
        tick: 0,
        revision: 0,
        request: 0,
        handle: Uint8Array.from(handle),
        width: 1024,
        height: 512,
        pixelFormat: 'bgra',
      },
      sendReleaseScope,
    ).catch(() => {
      sendReleaseScope()
    })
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
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error(`engine worker timed out waiting for ${String(msg.type)}`))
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
        reject(err instanceof Error ? err : new Error(String(err)))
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
      throw new Error(`engine worker is not running for ${String(msg.type)}`)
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
      if (this.table) {
        this.table.clear()
        this.table = null
      }
      if (this.scopeTable) {
        this.scopeTable.clear()
        this.scopeTable = null
      }
      try {
        this.table = new this.SurfaceTableCtor(info.surfaceIds, this.childPid)
        if (Array.isArray(info.scopeSurfaceIds) && info.scopeSurfaceIds.length > 0) {
          this.scopeTable = new this.SurfaceTableCtor(info.scopeSurfaceIds, this.childPid)
        }
      } catch (err) {
        this.activeOpenGeneration = 0
        this.activeInfo = null
        this.options.onCacheStatus?.(this.emptyCacheStatus())
        if (this.table) {
          this.table.clear()
          this.table = null
        }
        if (this.scopeTable) {
          this.scopeTable.clear()
          this.scopeTable = null
        }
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
      return info
    } catch (error) {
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

  async audioTelemetry(): Promise<{
    samplePosition: number
    timeSeconds: number
    frame: number
    playing: boolean
    peakL: number
    peakR: number
    rmsL: number
    rmsR: number
    underruns: number
    headless: boolean
  }> {
    if (this.activeOpenGeneration === 0) {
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
      }
    }
    const res = await this.request({ type: 'audioTelemetry' }, 5000)
    return res.telemetry as {
      samplePosition: number
      timeSeconds: number
      frame: number
      playing: boolean
      peakL: number
      peakR: number
      rmsL: number
      rmsR: number
      underruns: number
      headless: boolean
    }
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

  /**
   * Closes the open project's playback (the page left the editor): the engine frees the project's decoders, caches and
   * frames now, and a crash no longer reopens it. Opens already asked for run first; an open asked for after this call
   * replaces the project itself, so the close is skipped.
   */
  async close(): Promise<void> {
    const calls = this.openCalls
    // forget the project first: a crash recovery still waiting to restart the worker then does not reopen it
    this.lastOpen = null
    this.lastSnapshot = null
    this.patchesSinceSnapshot = []
    // a recovery already reopening it, or an open asked for earlier, finishes first, so this close closes what it
    // opened
    while (this.recovering || this.openLoopPromise) await (this.recovering ?? this.openLoopPromise)
    if (this.openCalls !== calls || this.shuttingDown) return
    this.lastOpen = null
    this.lastSnapshot = null
    this.patchesSinceSnapshot = []
    if (this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) return
    const child = this.child
    this.activeOpenGeneration = 0
    this.activeInfo = null
    this.forgetSlotsOut()
    if (this.table) {
      this.table.clear()
      this.table = null
    }
    if (this.scopeTable) {
      this.scopeTable.clear()
      this.scopeTable = null
    }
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
    for (const release of held) release()
    return held.length
  }

  /** Forgets the frames and scope pictures out with Chromium, without releasing them (their tables are gone). */
  private forgetSlotsOut(): void {
    this.inFlightSlots.clear()
    this.scopeSlotsOut.clear()
  }

  /** Triggers a real native `std::process::abort()` inside the isolated worker (for crash-recovery tests). */
  abortForTest(): void {
    this.post({ type: 'abort' })
  }

  async waitRecovery(): Promise<void> {
    if (this.recovering) await this.recovering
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
          const res = await this.sendWorkerRequest(child, { type: 'close' }, 10000)
          if (res.closedReport) this.options.onClosedReport?.(res.closedReport as EngineClosedReport)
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
    if (this.table) {
      this.table.clear()
      this.table = null
    }
    if (this.scopeTable) {
      this.scopeTable.clear()
      this.scopeTable = null
    }
    return counts
  }
}
