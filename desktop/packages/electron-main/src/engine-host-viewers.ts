import {
  TransportTimeoutError,
  type MediaViewerInfo,
  type MediaViewerKey,
  type MediaViewerSpec,
  type MediaViewerTelemetry,
  type PlayOptions,
} from '@editor/host-bridge'
import path from 'node:path'
import { isMediaViewerKey } from './channels'
import { EngineHostBridgeRpc } from './engine-host-bridge-rpc'
import {
  absNow,
  DEFAULT_VIEWER_OPEN_TIMEOUT_MS,
  DEFAULT_VIEWER_PREROLL,
  DEFAULT_VIEWER_RING,
  silentViewerTelemetry,
  type EnginePlaybackInfo,
  type NativeSurfaceTable,
  type ViewerRecord,
} from './engine-host-env'
import { sendEngineFrame } from './frames'

export class EngineHostViewersBase extends EngineHostBridgeRpc {
  protected viewers = new Map<MediaViewerKey, ViewerRecord>()
  private viewerOps = new Map<MediaViewerKey, Promise<void>>()
  private pendingViewerGenerations = new Map<MediaViewerKey, number>()
  private viewerGeneration = 0
  protected viewerSlotsOut = new Map<string, { viewportKey: MediaViewerKey; release: () => void }>()

  protected override handleViewerFrame(msg: Record<string, unknown>): void {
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
  protected dropViewerSurfaces(): void {
    for (const [key, record] of this.viewers) this.retireViewer(key, record)
    this.viewerSlotsOut.clear()
  }

  /** Reopens, each after the open or close already queued on its key, the viewers the last crash retired. */
  protected override async reopenViewers(): Promise<void> {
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
}
