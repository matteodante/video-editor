/**
 * Electron main-process supervisor for the isolated Rust engine `utilityProcess` (D23, Gate A3b).
 *
 * Runs zero `wgpu`, Metal, DX12 or FFmpeg code in Electron's main process: holds only `SurfaceTable` (looked up once
 * per ring open/resize) and forwards frame slot handles to the window through `sendEngineFrame`. If the engine process
 * crashes natively (`SIGABRT`/`SIGSEGV`), the main process and window stay alive; `EngineHost` drops the old
 * `SurfaceTable`, spawns a fresh `utilityProcess`, and automatically replays the last opened project and playhead.
 */
import { utilityProcess, type UtilityProcess, type WebFrameMain } from 'electron'
import { createRequire } from 'node:module'
import { sendEngineFrame } from './frames'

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
  private pendingOpen: PendingOpenEntry | null = null
  private lastScopeConfig: { enabled: boolean; mode: string; intensity?: number } | null = null
  private lastMonitor: { volume: number; muted: boolean } | null = null
  private lastSeekFrame = 0
  private lastRequest = 0
  private shuttingDown = false
  private recovering: Promise<void> | null = null
  private cancelBackoff: (() => void) | null = null
  private consecutiveCrashes = 0
  private lastProxies: Record<string, string> = {}

  constructor(options: EngineHostOptions) {
    this.options = options
    const callerRef = typeof __filename === 'string' ? __filename : import.meta.url
    const addon = createRequire(callerRef)(options.addonPath) as MainAddon
    this.SurfaceTableCtor = addon.SurfaceTable
  }

  get pid(): number {
    return this.childPid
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
    child.stderr?.on('data', (chunk: Buffer) => {
      const line = chunk.toString('utf8').trim()
      if (line) console.error(`[engine-worker] ${line}`)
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
          this.childPid = Number(msg.pid ?? 0)
          resolve()
          return
        }
        if (msg.type === 'frame') {
          this.consecutiveCrashes = 0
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
        if (this.child !== child) return
        const exitedPid = this.childPid
        this.child = null
        this.childPid = 0
        this.readyPromise = null
        this.workerReady = false
        this.activeOpenGeneration = 0
        this.activeInfo = null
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
          this.consecutiveCrashes += 1
          const limit = this.options.maxRestarts ?? 3
          if (this.consecutiveCrashes > limit) {
            this.options.onCommandError?.('recover', `engine crashed ${this.consecutiveCrashes} times in a row; automatic restart stopped`)
            return
          }
          const delay = (this.options.restartBackoffMs ?? 250) * 2 ** (this.consecutiveCrashes - 1)
          this.recovering = this.recoverAfterCrash(delay)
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
      this.options.onRecovered?.({ pid: this.childPid, recoveryMs: absNow() - started })
    } catch (error) {
      this.options.onCommandError?.('recover', error instanceof Error ? error.message : String(error))
    } finally {
      this.recovering = null
    }
  }

  private handleFrame(msg: Record<string, unknown>): void {
    const openGen = Number(msg.openGeneration)
    if (openGen !== this.activeOpenGeneration || !this.table || !this.activeInfo) return
    const slot = Number(msg.slot)
    const generation = Number(msg.generation)
    const request = Number(msg.request)
    if (Number.isFinite(request) && this.lastRequest > 0 && request < this.lastRequest) {
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
      return
    }
    const target = this.options.getTargetFrame()
    if (!target) {
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
      return
    }
    const receivedAt = absNow()
    const sentAt = Number(msg.sentAt ?? receivedAt)
    this.options.onFrameDelivered?.({
      n: Number(msg.n),
      request,
      revision: Number(msg.revision),
      at: receivedAt,
      ready: Number(msg.ready ?? receivedAt),
      ipcHopMs: Math.max(0, receivedAt - sentAt),
    })
    let handle: Buffer
    try {
      handle = this.table.handleFor(slot)
    } catch {
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
      return
    }
    let releaseSent = false
    const sendRelease = () => {
      if (releaseSent) return
      releaseSent = true
      this.post({ type: 'release', openGeneration: openGen, slot, generation })
    }
    sendEngineFrame(
      target,
      {
        n: Number(msg.n),
        tick: Number(msg.tick),
        revision: Number(msg.revision),
        request,
        handle: Uint8Array.from(handle),
        width: this.activeInfo.width,
        height: this.activeInfo.height,
        pixelFormat: this.activeInfo.pixelFormat,
      },
      sendRelease,
    ).catch(() => {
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
    let releaseSent = false
    const sendReleaseScope = () => {
      if (releaseSent) return
      releaseSent = true
      this.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
    }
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
    if (!options.fromRecovery) {
      this.lastRequest = 0
    }
    const openedSnapshotVersion = this.snapshotVersion
    const openedRevision = params.revision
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
      this.activeOpenGeneration = Number(res.openGeneration)
      this.activeInfo = info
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
    if (!this.openInFlight && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'play', frame, request })
    }
  }

  playSpan(frame: number, end: number | undefined, rateNum: number, rateDen: number, loopFrom: number | undefined, request?: number): void {
    this.lastSeekFrame = frame
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    if (!this.openInFlight && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'playSpan', frame, end, rateNum, rateDen, loopFrom, request })
    }
  }

  stop(request?: number): void {
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    if (!this.openInFlight && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'stop', request })
    }
  }

  seek(frame: number, request?: number): void {
    this.lastSeekFrame = frame
    if (request) this.lastRequest = Math.max(this.lastRequest, request)
    if (!this.openInFlight && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'seek', frame, request })
    }
  }

  documentSnapshot(text: string, revision: number, media?: Record<string, string>): void {
    const clonedMedia = media ? { ...media } : undefined
    if (this.pendingOpen) {
      this.pendingOpen.snapshot = { text, revision, media: clonedMedia }
      this.pendingOpen.patches = []
      if (media && Object.keys(media).length > 0) {
        this.pendingOpen.params.media = { ...this.pendingOpen.params.media, ...media }
      }
      return
    }
    if (this.lastOpen) {
      this.lastOpen.project = text
      this.lastOpen.revision = revision
      if (media && Object.keys(media).length > 0) {
        this.lastOpen.media = { ...this.lastOpen.media, ...media }
      }
    }
    this.lastSnapshot = { text, revision, media: clonedMedia }
    this.snapshotVersion += 1
    this.patchesSinceSnapshot = []
    if (!this.openInFlight && !this.recovering && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'snapshot', text, revision, media })
    }
  }

  documentPatch(text: string, revision: number, media?: Record<string, string>): void {
    const clonedMedia = media ? { ...media } : undefined
    if (this.pendingOpen) {
      if (media && Object.keys(media).length > 0) {
        this.pendingOpen.params.media = { ...this.pendingOpen.params.media, ...media }
      }
      this.appendPatch(this.pendingOpen.patches, { text, revision, media: clonedMedia })
      return
    }
    if (this.lastOpen && media && Object.keys(media).length > 0) {
      this.lastOpen.media = { ...this.lastOpen.media, ...media }
    }
    this.appendPatch(this.patchesSinceSnapshot, { text, revision, media: clonedMedia })
    if (!this.openInFlight && !this.recovering && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'patch', text, revision, media })
    }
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
