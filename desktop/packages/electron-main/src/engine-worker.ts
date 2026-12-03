/**
 * Isolated Rust engine worker (Electron `utilityProcess`, D23 / Gate A3b).
 *
 * Owns the native engine addon (`openProject`, `engineCounts`, `nativeAbort`), GPU device, FFmpeg decoders and
 * `SharedTexturePresenter` ring. Never runs in Electron's main process: if FFmpeg or a GPU driver aborts, only this
 * child process exits and `EngineHost` restarts it seamlessly without losing the app window or unsaved edits.
 *
 * Started by `EngineHost` via `utilityProcess.fork(...)` with `EDITOR_ENGINE_ADDON` pointing to the `.node` addon.
 */
import * as fs from 'node:fs/promises'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'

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
  playSpan(from: number, end: number | undefined, rateNum: number, rateDen: number, repeat: number | undefined, request?: number): number
  release(slot: number, generation: number): void
  releaseScope(slot: number, generation: number): void
  close(): void
  documentSnapshot(project: string, revision: number, media?: Record<string, string>): void
  documentPatch(patch: string, revision: number, media?: Record<string, string>): void
  setProxies(proxies: Record<string, string>): void
  setMonitorAudio(volume: number, muted: boolean): void
  startAudio(request: number, fromFrame?: number): void
  ramPreview(from: number, end: number | undefined, request?: number): number
  cacheStatus(): NativeRamCacheStatus
  clearRamCache(): void
  audioTelemetry(): {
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

interface EngineAddon {
  /** Compiles the project shaders on a thread of the engine's own, so the first open is as fast as the next ones. */
  prewarmPlayback?(): void
  /** Whether the playback device was lost (a driver reset): only a new process gets a new one. */
  gpuDeviceLost?(): boolean
  openProject(description: Record<string, unknown>): NativePlayback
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
  exportCapabilities(): { codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }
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
}

const addonPath = process.env.EDITOR_ENGINE_ADDON
if (!addonPath) throw new Error('EDITOR_ENGINE_ADDON is not set')

const addon = createRequire(__filename)(addonPath) as EngineAddon
const port = (process as unknown as { parentPort: Electron.ParentPort }).parentPort
if (!port) throw new Error('engine-worker must run inside an Electron utilityProcess')
addon.prewarmPlayback?.()

/** The exit code of a worker whose playback device was lost: EngineHost restarts it as after a crash. */
const DEVICE_LOST_EXIT_CODE = 75
// After a driver reset (a game crashing on the shared PC) the device is lost and this process cannot make a new one:
// exit, so EngineHost starts a new worker and reopens the project where it was.
setInterval(() => {
  if (!addon.gpuDeviceLost?.()) return
  process.stderr.write('[engine-worker] the playback device was lost (a driver reset): restarting the engine\n')
  process.exit(DEVICE_LOST_EXIT_CODE)
}, 1000).unref()

let playback: NativePlayback | null = null
let generation = 0
let connectedAt = 0
let lastCacheVersion = -1
let lastCacheActive = false
let cachePollTimer: ReturnType<typeof setInterval> | null = null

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
        let closedReport = null
        if (playback) {
          closedReport = reportClose(playback, generation)
          playback = null
          port.postMessage({ type: 'cacheStatus', openGeneration: generation, status: emptyCacheStatus() })
        }
        const closedAt = performance.now()
        const p = addon.openProject({
          project: msg.project,
          media: msg.media,
          ring: msg.ring,
          playerWidth: msg.playerWidth,
          playerHeight: msg.playerHeight,
          devicePixelRatio: msg.devicePixelRatio,
          quality: msg.quality,
          ...(typeof msg.cacheDir === 'string' ? { cacheDir: msg.cacheDir } : {}),
        })
        const madeAt = performance.now()
        try {
          p.documentSnapshot(msg.project as string, msg.revision as number, msg.media as Record<string, string>)
          // where an open's time goes, for `open.ok`: closing the playback before, making the new one, its document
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
              openGeneration: myGen,
              mode: frame.mode,
              slot: frame.slot,
              generation: frame.generation,
            })
          })
          playback = p
          reply({ type: 'opened', info, openGeneration: myGen, closedReport, phases })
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
        playback.documentPatch(msg.text as string, msg.revision as number, msg.media as Record<string, string> | undefined)
        break
      case 'setProxies':
        playback?.setProxies((msg.proxies ?? {}) as Record<string, string>)
        break
      case 'setMonitorAudio':
        playback?.setMonitorAudio(Number(msg.volume ?? 1), Boolean(msg.muted))
        break
      case 'audioTelemetry':
        reply({
          type: 'audioTelemetryResult',
          telemetry: playback
            ? playback.audioTelemetry()
            : {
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
              },
        })
        break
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
        reply({ type: 'closed', closedReport, counts: addon.engineCounts() })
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
          },
        })
        break
      case 'abort':
        addon.nativeAbort()
        break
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
