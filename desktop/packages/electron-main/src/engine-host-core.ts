import { utilityProcess, type UtilityProcess } from 'electron'
import {
  EngineRefusalError,
  TransportTimeoutError,
  WorkerExitedError,
  type NativeRenderQueueSnapshot,
  type SessionDelta,
} from '@editor/host-bridge'
import { createRequire } from 'node:module'
import {
  absNow,
  DEFAULT_STARTUP_TIMEOUT_MS,
  ensureWindowsAddonRuntimeEnv,
  resolvePluginWorkerBinEnv,
  resolveSurfaceAddonPath,
  STABLE_WORKER_MS,
  type EngineClosedReport,
  type EngineCounts,
  type EngineHostOptions,
  type MainAddon,
  type PatchRecord,
  type SnapshotRecord,
} from './engine-host-env'

export interface ActiveSessionRecord {
  journalPath: string
  projectJson: string
  savedProjectPath?: string
  media?: Record<string, string>
}

export class EngineHostCore {
  protected readonly options: EngineHostOptions
  protected readonly SurfaceTableCtor: MainAddon['SurfaceTable']
  protected child: UtilityProcess | null = null
  protected workerEpoch = 0
  protected childPid = 0
  protected readyPromise: Promise<void> | null = null
  protected workerReady = false
  protected abortStartup: ((err: Error) => void) | null = null
  protected nextId = 1
  protected pending = new Map<
    number,
    { resolve: (value: Record<string, unknown>) => void; reject: (error: Error) => void }
  >()
  protected lastSnapshot: SnapshotRecord | null = null
  protected patchesSinceSnapshot: PatchRecord[] = []
  protected shuttingDown = false
  protected recovering: Promise<void> | null = null
  /** The viewers' reopen after the last recovery; nothing but `waitRecovery` waits for it. */
  protected reopeningViewers: Promise<void> | null = null
  protected cancelBackoff: (() => void) | null = null
  protected consecutiveCrashes = 0
  protected workerReadyAt = 0
  protected sessionEpoch = 0
  protected activeSession: ActiveSessionRecord | null = null
  protected framesSendErrors = 0

  constructor(options: EngineHostOptions) {
    this.options = options
    ensureWindowsAddonRuntimeEnv(options.addonPath)
    const surfaceAddonPath = resolveSurfaceAddonPath(options.addonPath, options.surfaceAddonPath)
    const callerRef = typeof __filename === 'string' ? __filename : import.meta.url
    const addon = createRequire(callerRef)(surfaceAddonPath) as MainAddon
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

  protected resetPlaybackState(): void {}
  protected handleFrame(_msg: Record<string, unknown>): void {}
  protected handleScopeFrame(_msg: Record<string, unknown>): void {}
  protected handleViewerFrame(_msg: Record<string, unknown>): void {}
  protected handleCacheStatusMessage(_msg: Record<string, unknown>): void {}
  protected onWorkerExitCleanup(): void {}
  protected async recoverAfterCrash(_delayMs: number): Promise<void> {}
  protected async reopenViewers(): Promise<void> {}
  protected onShutdownBeforeClose(): void | Promise<void> {}
  protected onShutdownCleanup(): void {}

  protected async spawn(fromRecovery = false): Promise<void> {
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
          this.resetPlaybackState()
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
          this.handleCacheStatusMessage(msg)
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
        this.onWorkerExitCleanup()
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

  protected post(msg: Record<string, unknown>): void {
    this.child?.postMessage(msg)
  }

  protected sendWorkerRequest(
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

  protected async request(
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

  abortForTest(): void {
    this.post({ type: 'abort' })
  }

  async waitRecovery(): Promise<void> {
    while (this.recovering || this.reopeningViewers) await (this.recovering ?? this.reopeningViewers)
  }

  async closeAndShutdown(): Promise<EngineCounts> {
    this.shuttingDown = true
    this.cancelBackoff?.()
    await this.onShutdownBeforeClose()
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
        this.resetPlaybackState()
      }
    }
    for (const entry of this.pending.values()) {
      entry.reject(new Error('EngineHost is shutting down'))
    }
    this.pending.clear()
    this.onShutdownCleanup()
    return counts
  }
}
