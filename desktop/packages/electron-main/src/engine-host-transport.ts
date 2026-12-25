import {
  EMPTY_AUDIO_TELEMETRY,
  isViewportKey,
  type AudioTelemetry,
  type CameraViewOptions,
  type MulticamViewSpec,
  type RamCacheStatus,
  type ViewportAttachment,
  type ViewportKey,
} from '@editor/host-bridge'
import type {
  EngineOpenParams,
  EnginePlaybackInfo,
  PatchRecord,
  PendingOpenEntry,
} from './engine-host-env'
import { createProgramFrameState, setViewportTable } from './engine-host-frames'
import { EngineHostViewersBase } from './engine-host-viewers'

export class EngineHostTransportBase extends EngineHostViewersBase {
  protected readonly frameState = createProgramFrameState()
  protected activeOpenGeneration = 0
  protected activeInfo: EnginePlaybackInfo | null = null
  protected lastOpen: EngineOpenParams | null = null
  protected snapshotVersion = 0
  protected openInFlight = false
  protected pendingOpen: PendingOpenEntry | null = null
  protected lastScopeConfig: { enabled: boolean; mode: string; intensity?: number } | null = null
  protected lastMonitor: { volume: number; muted: boolean } | null = null
  protected lastCameraView: CameraViewOptions | null = null
  protected lastMulticamView: MulticamViewSpec | null = null
  protected lastSeekFrame = 0
  protected lastRequest = 0
  protected lastProxies: Record<string, string> = {}

  protected appendPatch(list: PatchRecord[], entry: PatchRecord): void {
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

  protected emptyCacheStatus(): RamCacheStatus {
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

  setProxies(proxies: Record<string, string>): void {
    this.lastProxies = { ...proxies }
    if (this.activeOpenGeneration > 0) {
      this.post({ type: 'setProxies', proxies })
    }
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
    try {
      const res = await this.sendWorkerRequest(this.child, { type: 'cacheStatus' }, 5000)
      return (res.status as RamCacheStatus) ?? this.emptyCacheStatus()
    } catch (error) {
      this.options.onDiag?.('engine', 'cmd.cacheStatus.fallback', {
        error: error instanceof Error ? error.message : String(error),
      })
      return this.emptyCacheStatus()
    }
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

  previewCommand(commandJson: string, compositionId?: string): void {
    if (!this.pendingOpen && !this.openInFlight && !this.recovering && this.activeOpenGeneration > 0 && this.child && this.workerReady) {
      this.post({ type: 'previewCommand', commandJson, compositionId: compositionId ?? this.lastOpen?.compositionId ?? null })
    }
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
    setViewportTable(this.frameState, this.SurfaceTableCtor, this.childPid, viewport)
    return viewport
  }

  async detachViewport(viewportKey: ViewportKey): Promise<boolean> {
    if (!isViewportKey(viewportKey)) {
      throw new Error(`unknown viewport key: ${viewportKey}`)
    }
    const res = await this.request({ type: 'detachViewport', viewportKey }, 10000)
    const detached = Boolean(res.detached)
    const prev = this.frameState.viewportTables.get(viewportKey)
    if (prev) {
      prev.table.clear()
      this.frameState.viewportTables.delete(viewportKey)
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
}
