import {
  TransportTimeoutError,
  WorkerExitedError,
  type CompositionHistoryDepth,
  type RamCacheStatus,
} from '@editor/host-bridge'
import fs from 'node:fs'
import {
  absNow,
  ensureWindowsAddonRuntimeEnv,
  resolvePluginWorkerBinEnv,
  resolveSurfaceAddonPath,
  type EngineClosedReport,
  type EngineCounts,
  type EngineFrameTiming,
  type EngineHostOptions,
  type EngineOpenParams,
  type EnginePlaybackInfo,
  type SnapshotRecord,
  type SubtitleCueInfo,
  type VisionModelInfo,
} from './engine-host-env'
import {
  buildMainDiagnostics,
  clearViewportTables,
  deliverProgramFrame,
  deliverScopeFrame,
  notifySlotsDrained,
  setViewportTable,
  waitForInFlightSlotsDrain,
  type FrameDeliveryHostView,
} from './engine-host-frames'
import { EngineHostTransportBase } from './engine-host-transport'

export {
  ensureWindowsAddonRuntimeEnv,
  resolvePluginWorkerBinEnv,
  resolveSurfaceAddonPath,
  type EngineClosedReport,
  type EngineCounts,
  type EngineFrameTiming,
  type EngineHostOptions,
  type EngineOpenParams,
  type EnginePlaybackInfo,
  type SubtitleCueInfo,
  type VisionModelInfo,
}

export class EngineHost extends EngineHostTransportBase {
  private openLoopPromise: Promise<void> | null = null
  private closingPlayback: Promise<void> | null = null
  private openCalls = 0

  private frameHostView(): FrameDeliveryHostView {
    const self = this
    return {
      options: this.options,
      get child() {
        return self.child
      },
      get workerReady() {
        return self.workerReady
      },
      get workerEpoch() {
        return self.workerEpoch
      },
      get activeOpenGeneration() {
        return self.activeOpenGeneration
      },
      get activeInfo() {
        return self.activeInfo
      },
      get openInFlight() {
        return self.openInFlight
      },
      get lastRequest() {
        return self.lastRequest
      },
      get lastSeekFrame() {
        return self.lastSeekFrame
      },
      get framesSendErrors() {
        return self.framesSendErrors
      },
      set framesSendErrors(v: number) {
        self.framesSendErrors = v
      },
      post: (msg) => this.post(msg),
    }
  }

  protected override resetPlaybackState(): void {
    this.activeOpenGeneration = 0
    this.activeInfo = null
  }

  protected override handleFrame(msg: Record<string, unknown>): void {
    deliverProgramFrame(this.frameHostView(), this.frameState, msg)
  }

  protected override handleScopeFrame(msg: Record<string, unknown>): void {
    deliverScopeFrame(this.frameHostView(), this.frameState, msg)
  }

  protected override handleCacheStatusMessage(msg: Record<string, unknown>): void {
    if (Number(msg.openGeneration) === this.activeOpenGeneration && msg.status) {
      this.options.onCacheStatus?.(msg.status as RamCacheStatus)
    }
  }

  protected override onWorkerExitCleanup(): void {
    this.activeOpenGeneration = 0
    this.activeInfo = null
    this.options.onCacheStatus?.(this.emptyCacheStatus())
    this.forgetSlotsOut()
    clearViewportTables(this.frameState)
    this.dropViewerSurfaces()
  }

  protected override async onShutdownBeforeClose(): Promise<void> {
    if (this.pendingOpen) {
      const cancelled = this.pendingOpen
      this.pendingOpen = null
      for (const w of cancelled.waiters) w.reject(new Error('EngineHost is shutting down'))
    }
    // Stop producing frames before discarding the release callbacks. A final seek can
    // still be in the native queue when the window closes.
    const child = this.child
    if (child && this.workerReady && this.activeOpenGeneration > 0) {
      this.activeOpenGeneration = 0
      this.activeInfo = null
      await this.sendWorkerRequest(child, { type: 'stopPlayback' }, 1000).catch(() => {})
    }
    if (child && this.child === child && this.workerReady) await waitForInFlightSlotsDrain(this.frameState, 500)
    this.forgetSlotsOut()
  }

  protected override onShutdownCleanup(): void {
    clearViewportTables(this.frameState)
    this.dropViewerSurfaces()
    this.viewers.clear()
  }

  protected override async recoverAfterCrash(delayMs: number): Promise<void> {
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
        const recoveryTimeoutMs = Math.max(1, this.options.recoveryTimeoutMs ?? 15000)
        let rev = 0
        let projectJson = this.activeSession.projectJson
        let undoDepth = 0
        let redoDepth = 0
        let compositionDepths: Record<string, CompositionHistoryDepth> | undefined
        let fallback = false
        let partialRecovery = false
        let recoveryWarning: string | undefined
        let quarantinedJournalPath: string | undefined
        try {
          const recovered = await this.sendWorkerRequest(
            child,
            {
              type: 'recoverJournal',
              journalPath: this.activeSession.journalPath,
              media: this.activeSession.media,
            },
            recoveryTimeoutMs,
          )
          rev = Number(recovered.revision ?? 0)
          if (typeof recovered.projectJson === 'string' && recovered.projectJson.length > 0) {
            projectJson = recovered.projectJson
          }
          undoDepth = Number(recovered.undoDepth ?? 0)
          redoDepth = Number(recovered.redoDepth ?? 0)
          if (recovered.compositionDepths && typeof recovered.compositionDepths === 'object') {
            compositionDepths = recovered.compositionDepths as Record<
              string,
              CompositionHistoryDepth
            >
          }
          const notice = recovered.recoveryNotice as
            | { partialRecovery?: boolean; reason?: string; quarantinedPath?: string }
            | undefined
          if (notice) {
            partialRecovery = Boolean(notice.partialRecovery)
            if (typeof notice.reason === 'string' && notice.reason.length > 0) {
              recoveryWarning = notice.reason
            }
            if (typeof notice.quarantinedPath === 'string' && notice.quarantinedPath.length > 0) {
              quarantinedJournalPath = notice.quarantinedPath
            }
          }
        } catch (recoverErr) {
          if (
            recoverErr instanceof TransportTimeoutError ||
            recoverErr instanceof WorkerExitedError
          ) {
            this.options.onDiag?.(
              'worker',
              'worker.recover_timeout',
              {
                message: recoverErr.message,
                journalPath: this.activeSession.journalPath,
              },
              'error',
            )
            this.options.onSessionRecovered?.({
              revision: 0,
              projectJson: '',
              undoDepth: 0,
              redoDepth: 0,
              recoveryTimedOut: true,
              recoveryWarning: recoverErr.message,
            })
            throw recoverErr
          }
          fallback = true
          recoveryWarning = recoverErr instanceof Error ? recoverErr.message : String(recoverErr)
          compositionDepths = {}
          let fallbackJson = this.activeSession.projectJson
          if (this.activeSession.savedProjectPath) {
            try {
              const savedText = fs.readFileSync(this.activeSession.savedProjectPath, 'utf8')
              if (savedText.trim().length > 0) {
                fallbackJson = savedText
              }
            } catch {}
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
            recoveryTimeoutMs,
          )
          rev = Number(opened.revision ?? 0)
          const openNotice = opened.recoveryNotice as
            | { quarantinedPath?: string; reason?: string }
            | undefined
          if (
            typeof openNotice?.quarantinedPath === 'string' &&
            openNotice.quarantinedPath.length > 0
          ) {
            quarantinedJournalPath = openNotice.quarantinedPath
          }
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
          ...(compositionDepths !== undefined ? { compositionDepths } : {}),
          ...(fallback ? { fallback: true } : {}),
          ...(partialRecovery ? { partialRecovery: true } : {}),
          ...(recoveryWarning ? { recoveryWarning } : {}),
          ...(quarantinedJournalPath ? { quarantinedJournalPath } : {}),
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

  private async openInternal(
    params: EngineOpenParams,
    options: { fromRecovery: boolean },
  ): Promise<EnginePlaybackInfo> {
    this.openInFlight = true
    const hadActive = this.activeOpenGeneration > 0
    this.activeOpenGeneration = 0
    this.activeInfo = null
    const openedSnapshotVersion = this.snapshotVersion
    const openedRevision = params.revision
    const openStartedAt = absNow()
    try {
      if (!options.fromRecovery && hadActive && this.child && this.workerReady) {
        await this.sendWorkerRequest(this.child, { type: 'stopPlayback' }, 5000).catch(() => {})
      }
      if (
        !options.fromRecovery &&
        (this.frameState.inFlightSlots.size > 0 || this.frameState.scopeSlotsOut.size > 0)
      ) {
        await waitForInFlightSlotsDrain(this.frameState, 500)
      }
      if (!options.fromRecovery) {
        if (this.shuttingDown) {
          throw new Error('EngineHost is shutting down')
        }
        this.lastRequest = 0
      }
      this.forgetSlotsOut()
      clearViewportTables(this.frameState)
      this.options.onDiag?.('engine', 'open.start', {
        revision: params.revision,
        ring: params.ring,
        width: params.playerWidth,
        height: params.playerHeight,
        quality: params.quality ?? 1,
        mediaCount: Object.keys(params.media).length,
        fromRecovery: options.fromRecovery,
      })
      const res = await this.request({ type: 'open', ...params }, 30000, options.fromRecovery)
      if (res.closedReport) this.options.onClosedReport?.(res.closedReport as EngineClosedReport)
      const info = res.info as EnginePlaybackInfo
      clearViewportTables(this.frameState)
      try {
        setViewportTable(this.frameState, this.SurfaceTableCtor, this.childPid, {
          viewportKey: 'program',
          width: info.width,
          height: info.height,
          ring: info.ring,
          pixelFormat: info.pixelFormat,
          surfaceIds: info.surfaceIds,
        })
        if (Array.isArray(info.scopeSurfaceIds) && info.scopeSurfaceIds.length > 0) {
          setViewportTable(this.frameState, this.SurfaceTableCtor, this.childPid, {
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
        clearViewportTables(this.frameState)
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
      clearViewportTables(this.frameState)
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
        // Serialize an open issued during the stop/drain handshake behind close.
        if (this.closingPlayback) await this.closingPlayback.catch(() => {})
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
    if (this.closingPlayback) return this.closingPlayback
    if (this.activeOpenGeneration <= 0 || !this.child || !this.workerReady) return
    this.closingPlayback = this.closeActivePlayback()
    try {
      await this.closingPlayback
    } finally {
      this.closingPlayback = null
    }
  }

  private async closeActivePlayback(): Promise<void> {
    const child = this.child
    if (!child) return
    this.activeOpenGeneration = 0
    this.activeInfo = null
    // Native callbacks can own a slot before it is visible in the host maps.
    await this.sendWorkerRequest(child, { type: 'stopPlayback' }, 5000).catch(() => {})
    if (this.shuttingDown || this.child !== child || !this.workerReady) return
    await waitForInFlightSlotsDrain(this.frameState, 500)
    if (this.shuttingDown || this.child !== child || !this.workerReady) return
    this.forgetSlotsOut()
    clearViewportTables(this.frameState)
    this.options.onCacheStatus?.(this.emptyCacheStatus())
    const res = await this.sendWorkerRequest(child, { type: 'close' }, 10000)
    if (res.closedReport) this.options.onClosedReport?.(res.closedReport as EngineClosedReport)
    this.options.onDiag?.('engine', 'cmd.close', { counts: res.counts ?? null })
  }

  async collectDiagnostics(): Promise<Record<string, unknown>> {
    const main = buildMainDiagnostics(this.frameHostView(), this.frameState, this.viewers, this.viewerSlotsOut)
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
    const held = [...this.frameState.inFlightSlots.values()].map((entry) => entry.release)
    held.push(...this.frameState.scopeSlotsOut.values())
    held.push(...[...this.viewerSlotsOut.values()].map((out) => out.release))
    for (const release of held) release()
    return held.length
  }

  private forgetSlotsOut(): void {
    this.frameState.inFlightSlots.clear()
    this.frameState.scopeSlotsOut.clear()
    notifySlotsDrained(this.frameState)
  }
}
