import type { AudioTelemetry } from '@editor/host-bridge'
import type {
  NativePlayback,
  NativeRamCacheStatus,
  Viewer,
  WorkerContext,
  WorkerReply,
} from './engine-worker-types'

const VIEWER_KEYS = new Set(['source', 'trim-in', 'trim-out'])

const absNow = () => performance.timeOrigin + performance.now()

export function syncPlaybackWithSession(
  ctx: WorkerContext,
  extraMedia?: Record<string, string>,
): { needsReopen: boolean } {
  const { state } = ctx
  state.pendingPreview = null
  if (
    !state.playback ||
    state.playbackStopping ||
    !state.session ||
    typeof state.playback.syncFromSession !== 'function'
  ) {
    return { needsReopen: false }
  }
  try {
    state.playback.syncFromSession(state.session, state.activeCompositionId ?? undefined, extraMedia)
    return { needsReopen: false }
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err)
    if (msg.includes('size changed') || msg.includes('playback has stopped')) return { needsReopen: true }
    if (state.activeCompositionId && msg.includes('is not there')) {
      state.activeCompositionId = null
      try {
        state.playback.syncFromSession(state.session, undefined, extraMedia)
      } catch (fallbackErr) {
        const fallbackMsg = fallbackErr instanceof Error ? fallbackErr.message : String(fallbackErr)
        if (fallbackMsg.includes('size changed')) return { needsReopen: true }
        throw fallbackErr
      }
      return { needsReopen: true }
    }
    throw err
  }
}

function queuePreview(ctx: WorkerContext, preview: NonNullable<WorkerContext['state']['pendingPreview']>): void {
  const { state, port } = ctx
  state.pendingPreview = preview
  setImmediate(() => {
    const next = state.pendingPreview
    state.pendingPreview = null
    if (!next || !state.session || !state.playback || state.playbackStopping) return
    try {
      state.playback.previewCommand?.(state.session, next.commandJson, next.compositionId)
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error)
      port.postMessage({ type: 'commandError', what: 'previewCommand', message })
    }
  })
}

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

function emptyCacheStatus(ctx: WorkerContext) {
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
    totalFrames: ctx.state.playback?.info.frames ?? 0,
    version: 0,
  }
}

function emitCacheStatus(ctx: WorkerContext, force = false): void {
  const { state, port } = ctx
  if (!state.playback) return
  const status = normalizeCacheStatus(state.playback.cacheStatus())
  if (!force && status.version === state.lastCacheVersion && status.active === state.lastCacheActive) {
    return
  }
  state.lastCacheVersion = status.version
  state.lastCacheActive = status.active
  port.postMessage({ type: 'cacheStatus', openGeneration: state.generation, status })
}

function stopCachePolling(ctx: WorkerContext): void {
  const { state } = ctx
  if (state.cachePollTimer !== null) {
    clearInterval(state.cachePollTimer)
    state.cachePollTimer = null
  }
  state.lastCacheVersion = -1
  state.lastCacheActive = false
}

function startCachePolling(ctx: WorkerContext): void {
  stopCachePolling(ctx)
  ctx.state.cachePollTimer = setInterval(() => {
    emitCacheStatus(ctx, false)
  }, 150)
}

function reportClose(p: NativePlayback, gen: number) {
  p.stopForClose?.()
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

/** The viewer a command names, or null when that key is closed or was reopened since (a stale command). */
function liveViewer(ctx: WorkerContext, msg: Record<string, unknown>): Viewer | null {
  const viewer = ctx.state.viewers.get(String(msg.viewportKey ?? ''))
  return viewer && viewer.generation === Number(msg.viewerGeneration) ? viewer : null
}

function closeViewer(ctx: WorkerContext, key: string) {
  const viewer = ctx.state.viewers.get(key)
  if (!viewer) return null
  ctx.state.viewers.delete(key)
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

export function handlePlaybackMessage(
  ctx: WorkerContext,
  msg: Record<string, unknown>,
  reply: WorkerReply,
): boolean {
  const { addon, port, state } = ctx
  switch (msg.type) {
    case 'open': {
      stopCachePolling(ctx)
      state.pendingPreview = null
      const openStarted = performance.now()
      const nextCompId =
        typeof msg.compositionId === 'string' && msg.compositionId.length > 0
          ? msg.compositionId
          : null
      const nextJournalPath =
        typeof msg.journalPath === 'string' && msg.journalPath.length > 0 ? msg.journalPath : null
      let closedReport = null
      if (state.playback) {
        closedReport = reportClose(state.playback, state.generation)
        state.playback = null
        state.playbackStopping = false
        port.postMessage({ type: 'cacheStatus', openGeneration: state.generation, status: emptyCacheStatus(ctx) })
      }
      const closedAt = performance.now()
      let p: NativePlayback
      const usedSession = Boolean(state.session && typeof addon.openViewportForSession === 'function')
      if (state.session && typeof addon.openViewportForSession === 'function') {
        p = addon.openViewportForSession(state.session, {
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
        state.activeCompositionId = nextCompId
        const phases = {
          closeMs: Math.round(closedAt - openStarted),
          openMs: Math.round(madeAt - closedAt),
          snapshotMs: Math.round(performance.now() - madeAt),
        }
        state.generation += 1
        const myGen = state.generation
        const info = p.info
        state.connectedAt = absNow()
        p.connect((frame) => {
          if (state.playbackStopping && state.playback === p) {
            p.release(frame.slot, frame.generation)
            return
          }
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
            ready: state.connectedAt + frame.readyMs,
            sentAt: absNow(),
            fromCache: Boolean(frame.fromCache),
          })
        })
        p.connectScopes((frame) => {
          if (state.playbackStopping && state.playback === p) {
            p.releaseScope(frame.slot, frame.generation)
            return
          }
          port.postMessage({
            type: 'scopeFrame',
            viewportKey: 'scopes',
            openGeneration: myGen,
            mode: frame.mode,
            slot: frame.slot,
            generation: frame.generation,
          })
        })
        state.playback = p
        state.playbackStopping = false
        reply({ type: 'opened', info, openGeneration: myGen, usedSession, closedReport, phases })
        startCachePolling(ctx)
        emitCacheStatus(ctx, true)
      } catch (err) {
        stopCachePolling(ctx)
        try {
          p.close()
        } catch {}
        throw err
      }
      return true
    }
    case 'play':
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('play: the engine is not open')
      state.playback.play(msg.frame as number, msg.request as number | undefined)
      return true
    case 'playSpan':
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('playSpan: the engine is not open')
      state.playback.playSpan(
        msg.frame as number,
        msg.end as number | undefined,
        msg.rateNum as number,
        msg.rateDen as number,
        msg.loopFrom as number | undefined,
        msg.request as number | undefined,
      )
      return true
    case 'playReverse':
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('playReverse: the engine is not open')
      if (typeof state.playback.playReverse !== 'function') {
        throw new Error('playReverse is not supported by this native addon')
      }
      state.playback.playReverse(Number(msg.frame), Number(msg.speed), msg.request as number | undefined)
      return true
    case 'stopPlayback':
      if (state.playback) {
        state.playbackStopping = true
        const playback = state.playback
        playback.stopForClose?.()
        // Yield for queued native frame callbacks and releases from Chromium.
        // Keep the timeout bounded and let reportClose expose any real leak.
        const deadline = performance.now() + 500
        const drained = () => {
          if (state.playback === playback && playback.held > 0 && performance.now() < deadline) {
            setTimeout(drained, 5)
          } else {
            reply({ type: 'stoppedPlayback' })
          }
        }
        setTimeout(drained, 0)
      } else {
        reply({ type: 'stoppedPlayback' })
      }
      return true
    case 'stop':
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('stop: the engine is not open')
      state.playback.stop(msg.request as number | undefined)
      return true
    case 'seek':
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('seek: the engine is not open')
      state.playback.seek(msg.frame as number, msg.request as number | undefined)
      return true
    case 'startAudio':
      if (state.playbackStopping) return true
      state.playback?.startAudio(
        Number(msg.request),
        typeof msg.fromFrame === 'number' ? msg.fromFrame : undefined,
      )
      return true
    case 'setCameraView': {
      const optionsJson = typeof msg.optionsJson === 'string' ? msg.optionsJson : null
      state.playback?.setCameraView?.(optionsJson)
      reply({ type: 'setCameraViewResult' })
      return true
    }
    case 'setMulticamView': {
      const specJson = typeof msg.specJson === 'string' ? msg.specJson : null
      state.playback?.setMulticamView?.(specJson)
      reply({ type: 'setMulticamViewResult' })
      return true
    }
    case 'ramPreview': {
      if (!state.playback) throw new Error('ramPreview: the engine is not open')
      const reqNum = state.playback.ramPreview(
        Number(msg.from ?? 0),
        typeof msg.end === 'number' ? msg.end : undefined,
        typeof msg.request === 'number' ? msg.request : undefined,
      )
      emitCacheStatus(ctx, true)
      reply({ type: 'ramPreviewResult', request: reqNum })
      return true
    }
    case 'cacheStatus':
      reply({
        type: 'cacheStatusResult',
        status: state.playback ? normalizeCacheStatus(state.playback.cacheStatus()) : emptyCacheStatus(ctx),
      })
      return true
    case 'clearRamCache':
      state.playback?.clearRamCache()
      emitCacheStatus(ctx, true)
      reply({ type: 'clearRamCacheResult' })
      return true
    case 'snapshot':
      state.pendingPreview = null
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('documentSnapshot: the engine is not open')
      state.playback.documentSnapshot(msg.text as string, msg.revision as number, msg.media as Record<string, string> | undefined)
      return true
    case 'patch':
      state.pendingPreview = null
      if (state.playbackStopping) return true
      if (!state.playback) throw new Error('documentPatch: the engine is not open')
      if (state.session && typeof state.playback.applyPreviewPatch === 'function') {
        state.playback.applyPreviewPatch(
          state.session,
          msg.text as string,
          msg.revision as number,
          state.activeCompositionId ?? undefined,
          msg.media as Record<string, string> | undefined,
        )
      } else {
        state.playback.documentPatch(msg.text as string, msg.revision as number, msg.media as Record<string, string> | undefined)
      }
      return true
    case 'previewCommand':
      queuePreview(ctx, {
        commandJson: String(msg.commandJson ?? ''),
        compositionId:
          (typeof msg.compositionId === 'string' && msg.compositionId) || state.activeCompositionId || undefined,
      })
      return true
    case 'clearPreviewPatch':
      state.pendingPreview = null
      if (typeof msg.compositionId === 'string') {
        state.activeCompositionId = msg.compositionId.length > 0 ? msg.compositionId : null
      }
      if (state.playbackStopping) return true
      if (state.playback && state.session && typeof state.playback.clearPreviewPatch === 'function') {
        state.playback.clearPreviewPatch(
          state.session,
          state.activeCompositionId ?? undefined,
          msg.media as Record<string, string> | undefined,
        )
      }
      return true
    case 'attachViewport': {
      if (!state.playback || typeof state.playback.attachViewport !== 'function') {
        throw new Error('attachViewport: the engine is not open')
      }
      const viewport = state.playback.attachViewport(
        String(msg.viewportKey ?? ''),
        Number(msg.width ?? 0),
        Number(msg.height ?? 0),
        typeof msg.ring === 'number' ? msg.ring : undefined,
      )
      reply({ type: 'attachViewportResult', viewport })
      return true
    }
    case 'detachViewport': {
      if (!state.playback || typeof state.playback.detachViewport !== 'function') {
        throw new Error('detachViewport: the engine is not open')
      }
      const detached = state.playback.detachViewport(String(msg.viewportKey ?? ''))
      reply({ type: 'detachViewportResult', detached })
      return true
    }
    case 'listViewports':
      reply({
        type: 'listViewportsResult',
        viewports: state.playback && typeof state.playback.viewports === 'function' ? state.playback.viewports() : [],
      })
      return true
    case 'releaseViewport':
      if (state.playback && msg.openGeneration === state.generation) {
        const vk = String(msg.viewportKey ?? 'program')
        if (typeof state.playback.releaseViewport === 'function') {
          state.playback.releaseViewport(vk, Number(msg.slot), Number(msg.generation))
        } else if (vk === 'scopes') {
          state.playback.releaseScope(msg.slot as number, msg.generation as number)
        } else {
          state.playback.release(msg.slot as number, msg.generation as number)
        }
      }
      return true
    case 'setProxies':
      state.playback?.setProxies((msg.proxies ?? {}) as Record<string, string>)
      return true
    case 'setMonitorAudio':
      state.playback?.setMonitorAudio(Number(msg.volume ?? 1), Boolean(msg.muted))
      return true
    case 'setMixerLive':
      state.playback?.setMixerLive(
        String(msg.stripId ?? ''),
        typeof msg.volumeDb === 'number' ? msg.volumeDb : undefined,
        typeof msg.pan === 'number' ? msg.pan : undefined,
      )
      return true
    case 'releaseMixerLive':
      state.playback?.releaseMixerLive(String(msg.stripId ?? ''))
      return true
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
      reply({ type: 'audioTelemetryResult', telemetry: state.playback ? state.playback.audioTelemetry() : idle })
      return true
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
      const closedReport = closeViewer(ctx, key)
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
        state.viewers.set(key, viewer)
        reply({ type: 'viewerOpened', info: p.info, openMs: viewer.openMs, closedReport })
      } catch (err) {
        try {
          p.close()
        } catch {}
        throw err
      }
      return true
    }
    case 'closeViewer': {
      const closedReport = closeViewer(ctx, String(msg.viewportKey ?? ''))
      reply({ type: 'viewerClosed', closedReport, counts: addon.engineCounts() })
      return true
    }
    case 'viewerPlay': {
      const viewer = liveViewer(ctx, msg)
      if (!viewer) return true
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
      return true
    }
    case 'viewerPlayReverse': {
      const viewer = liveViewer(ctx, msg)
      if (!viewer) return true
      if (typeof viewer.playback.playReverse !== 'function') {
        throw new Error('playReverse is not supported by this native addon')
      }
      viewer.playback.playReverse(Number(msg.frame), Number(msg.speed), msg.request as number | undefined)
      return true
    }
    case 'viewerStop':
      liveViewer(ctx, msg)?.playback.stop(msg.request as number | undefined)
      return true
    case 'viewerSeek':
      liveViewer(ctx, msg)?.playback.seek(Number(msg.frame), msg.request as number | undefined)
      return true
    case 'viewerWarm':
      liveViewer(ctx, msg)?.playback.ramPreview(
        Number(msg.frame ?? 0),
        typeof msg.end === 'number' ? msg.end : undefined,
        msg.request as number | undefined,
      )
      return true
    case 'viewerStartAudio':
      liveViewer(ctx, msg)?.playback.startAudio(
        Number(msg.request),
        typeof msg.fromFrame === 'number' ? msg.fromFrame : undefined,
      )
      return true
    case 'viewerSetMonitor':
      liveViewer(ctx, msg)?.playback.setMonitorAudio(Number(msg.volume ?? 1), Boolean(msg.muted))
      return true
    case 'viewerTelemetry': {
      const viewer = liveViewer(ctx, msg)
      reply({
        type: 'viewerTelemetryResult',
        telemetry: viewer ? { ...silentTelemetry(), ...viewer.playback.audioTelemetry() } : silentTelemetry(),
      })
      return true
    }
    case 'releaseViewer':
      liveViewer(ctx, msg)?.playback.release(Number(msg.slot), Number(msg.generation))
      return true
    case 'release':
      if (state.playback && msg.openGeneration === state.generation) {
        state.playback.release(msg.slot as number, msg.generation as number)
      }
      return true
    case 'configureScopes':
      state.playback?.configureScopes(
        Boolean(msg.enabled),
        String(msg.mode ?? 'parade'),
        typeof msg.intensity === 'number' ? msg.intensity : undefined,
      )
      return true
    case 'releaseScope':
      if (state.playback && msg.openGeneration === state.generation) {
        state.playback.releaseScope(msg.slot as number, msg.generation as number)
      }
      return true
    case 'close': {
      stopCachePolling(ctx)
      state.activeCompositionId = null
      let closedReport = null
      if (state.playback) {
        closedReport = reportClose(state.playback, state.generation)
        state.playback = null
        state.playbackStopping = false
        port.postMessage({ type: 'cacheStatus', openGeneration: state.generation, status: emptyCacheStatus(ctx) })
      }
      const viewerReports = msg.viewers === true ? [...state.viewers.keys()].map((k) => closeViewer(ctx, k)) : []
      if (msg.viewers === true) {
        if (state.renderQueue) {
          try {
            state.renderQueue.close()
          } catch {}
          state.renderQueue = null
        }
        if (state.audioPluginWindowHost) {
          try {
            state.audioPluginWindowHost.closeAll()
          } catch {}
          state.audioPluginWindowHost = null
        }
        state.pendingRenderQueueSidecars.clear()
      }
      reply({ type: 'closed', closedReport, viewerReports, counts: addon.engineCounts() })
      return true
    }
    case 'counts':
      reply({ type: 'counts', counts: addon.engineCounts() })
      return true
    case 'diag':
      reply({
        type: 'diagResult',
        diag: {
          openGeneration: state.generation,
          hasPlayback: state.playback !== null,
          held: state.playback?.held ?? 0,
          ring: state.playback?.info.ring ?? 0,
          frames: state.playback?.info.frames ?? 0,
          failure: state.playback?.failure ?? null,
          gpuErrors: state.playback?.gpuErrors ?? 0,
          releaseErrors: state.playback?.releaseErrors ?? 0,
          reseeks: state.playback?.reseeks ?? 0,
          totalReseeks: state.playback?.totalReseeks ?? 0,
          gpuAllocatedMb: state.playback ? Math.round(state.playback.gpuAllocatedMb * 10) / 10 : 0,
          counts: addon.engineCounts(),
          audio: state.playback ? state.playback.audioTelemetry() : null,
          viewers: [...state.viewers].map(([viewportKey, viewer]) => ({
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
      return true
    case 'abort':
      addon.nativeAbort()
      return true
    default:
      return false
  }
}
