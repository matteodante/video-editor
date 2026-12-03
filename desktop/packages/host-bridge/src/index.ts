export type {
  AnimatablePropertiesExtension,
  BrandExtension,
  ClipPropertySectionProps,
  ColorProfileOption,
  ColorProfilesExtension,
  EditorExtensions,
  LogoProps,
  MediaLifecycleExtension,
  PreviewOverlayProps,
  SdkExtension,
  TelemetryExtension,
} from './extensions'

/**
 * HostBridge: everything `@editor/ui` asks of the system goes through this interface (Master Plan v8, section 5.4, the
 * first boundary). It imports nothing from a shell. One implementation today, ElectronHostBridge (the preload of
 * `@editor/electron-main`), injected at the root of the app; another shell would write its own and touch no panel.
 *
 * Members are added when the UI first needs them, never speculatively. The first is the engine's frame stream, which
 * only `<VideoViewport/>` reads.
 */
export interface HostBridge {
  /** The engine's finished frames, for `<VideoViewport/>` and nothing else. */
  readonly frames: FrameStream
  /** What the engine is asked to show. */
  readonly playback: Playback
  /** The editor's document, pushed to the engine (M3, D21): a snapshot, then what changed, each at its revision. */
  readonly document: DocumentPush
  /** Opens (or reopens) the native engine for the active project and preview viewport size (D23). */
  readonly engine?: EngineControl
  /** Native GPU scopes stream rendered from the engine's pre-blit working-space frames (Wave 7D). */
  readonly scopes?: ScopeStream
  /** Native disk workspace storage & atomic crash-safe saves (M8a). */
  readonly workspace?: WorkspaceBridge
  /** Native OS file pickers, path statting, folder scanning & media streaming URLs (M8a). */
  readonly files?: NativeFilesBridge
  /** Native Rust FFmpeg/GPU media probing, thumbnails, filmstrips & 720p H.264 proxies (M8b). */
  readonly media?: MediaPipelineBridge
  /** Native Rust real-time audio clock, speaker monitor control & stereo VU telemetry (M9). */
  readonly audio?: AudioBridge
  /** Native pipelined multi-codec hardware export & muxed audio (M10). */
  readonly export?: ExportBridge
  /** Native Rust stabilization methods & clip gyro/lens probing (M11, optional). */
  readonly stabilization?: StabilizationBridge
  /** Safe external HTTPS launcher for OAuth/docs links (M11, optional). */
  readonly shell?: ShellBridge
  /** Encrypted OS-backed cloud session + authenticated API relay (M11, optional). */
  readonly cloudAuth?: CloudAuthBridge
  /** Lazy main-supervised native AI worker & disk model cache (M11, optional). */
  readonly ai?: AiBridge
  /** Optional diagnostics sink used by automated gates/benchmarks to observe push and presentation timings. */
  readonly diagnostics?: HostDiagnostics
}

export interface AiTranscriptionOptions {
  readonly model?: string
  readonly language?: string
  readonly quantization?: string
}

export interface AiTranscriptChunk {
  readonly text: string
  readonly timestamp: readonly [number, number | null]
}

export interface AiTranscriptionProgress {
  readonly stage: 'loading' | 'decoding' | 'transcribing'
  readonly progress: number
  readonly message?: string
}

export interface AiTranscriptionResult {
  readonly text: string
  readonly chunks: readonly AiTranscriptChunk[]
}

export interface AiModelCacheEntry {
  readonly id: string
  readonly label: string
  readonly downloaded: boolean
  readonly totalBytes: number
  readonly path: string
}

export interface AiBridge {
  transcribe(
    jobId: string,
    absPath: string,
    options?: AiTranscriptionOptions,
    onProgress?: (progress: AiTranscriptionProgress) => void,
  ): Promise<AiTranscriptionResult>
  cancelTranscription(jobId: string): Promise<void>
  readonly models: {
    dir(): Promise<string>
    list(): Promise<readonly AiModelCacheEntry[]>
    delete(id: string): Promise<boolean>
  }
}

export interface SmoothingParameterSpec {
  readonly name: string
  readonly description: string
  readonly defaultNumber: number | null
  readonly defaultBool: boolean | null
  readonly min: number | null
  readonly max: number | null
  readonly unit: string | null
}

export interface SmoothingMethodSpec {
  readonly name: string
  readonly params: readonly SmoothingParameterSpec[]
}

export interface StabilizationProbeResult {
  readonly status: 'ready' | 'no-motion-data' | 'no-lens-profile' | 'unsupported' | 'error' | string
  readonly error?: string | null
  readonly lensName?: string | null
  readonly lensProfileJson?: string | null
  readonly frameCount: number
  readonly inputWidth: number
  readonly inputHeight: number
  readonly fps: number
}

export interface StabilizationBridge {
  methods(): Promise<readonly SmoothingMethodSpec[]>
  probe(absPath: string): Promise<StabilizationProbeResult>
}

export interface ShellBridge {
  openExternal(url: string): Promise<void>
}

export interface CloudAuthStatus {
  readonly signedIn: boolean
  readonly email?: string
}

export interface CloudAuthRequestOptions {
  readonly method?: string
  readonly headers?: Record<string, string>
  readonly body?: string
}

export interface CloudAuthResponse {
  readonly status: number
  readonly headers: Record<string, string>
  readonly body: string
}

export interface CloudAuthBridge {
  status(): Promise<CloudAuthStatus>
  request(url: string, init?: CloudAuthRequestOptions): Promise<CloudAuthResponse>
  setToken(token: string, email?: string): Promise<void>
  signOut(): Promise<void>
}

export interface ExportCapabilities {
  readonly codecs: readonly string[]
  readonly audioCodecs: readonly string[]
  readonly hardwareProres: boolean
}

export interface ExportJobRequest {
  readonly projectJson: string
  readonly mediaFiles: Record<string, string>
  readonly outPath: string
  readonly codec: string
  readonly audioCodec: string
  readonly width?: number
  readonly height?: number
  readonly bitsPerPixel?: number
  readonly bitRate?: number
  readonly audioBitRate?: number
  readonly fromFrame?: number
  readonly toFrame?: number
  readonly overwrite?: boolean
}

export interface ExportSummary {
  readonly path: string
  readonly frames: number
  readonly width: number
  readonly height: number
  readonly bytes: number
  readonly audioSamples: number
  readonly elapsedMs: number
  readonly codec: string
  readonly audioCodec: string
}

export interface ExportProgress {
  readonly jobId: string
  readonly status: 'running' | 'done' | 'cancelled' | 'error' | 'missing' | string
  readonly doneFrames: number
  readonly totalFrames: number
  readonly progress: number
  readonly fps: number
  readonly elapsedMs: number
  readonly etaMs?: number | null
  readonly error?: string | null
  readonly summary?: ExportSummary | null
}

export interface ExportBridge {
  capabilities(): Promise<ExportCapabilities>
  start(request: ExportJobRequest): Promise<string>
  progress(jobId: string): Promise<ExportProgress>
  cancel(jobId: string): Promise<boolean>
}

export interface AudioTelemetry {
  readonly samplePosition: number
  readonly timeSeconds: number
  readonly frame: number
  readonly playing: boolean
  readonly peakL: number
  readonly peakR: number
  readonly rmsL: number
  readonly rmsR: number
  readonly underruns: number
  readonly headless: boolean
}

export type DesktopMicrophoneAccess =
  | 'granted'
  | 'denied'
  | 'restricted'
  | 'not-determined'
  | 'unknown'

export interface AudioBridge {
  setMonitor(volume: number, muted: boolean): void
  telemetry(): Promise<AudioTelemetry>
  requestMicrophone?(): Promise<DesktopMicrophoneAccess>
}

export interface MediaWaveformResult {
  readonly peaks: Float32Array
  readonly duration: number
  readonly samplesPerSecond: number
}

export interface WorkspaceState {
  readonly activePath: string | null
  readonly cachePath: string
  readonly recentPaths: readonly string[]
}

export interface WorkspaceEntryStat {
  readonly exists: boolean
  readonly isFile: boolean
  readonly isDirectory: boolean
  readonly size: number
  readonly mtimeMs: number
}

export interface WorkspaceDirEntry {
  readonly name: string
  readonly kind: 'file' | 'directory'
}

export interface AtomicWriteOptions {
  readonly backupDir?: string
  readonly maxBackups?: number
}

export interface WorkspaceBridge {
  getState(): Promise<WorkspaceState>
  chooseDirectory(): Promise<WorkspaceState>
  selectDirectory(dirPath: string): Promise<WorkspaceState>
  forgetDirectory(dirPath: string): Promise<WorkspaceState>
  readBytes(relPath: string): Promise<Uint8Array>
  readText(relPath: string, options?: { readonly backupDir?: string }): Promise<string>
  writeBytes(relPath: string, data: Uint8Array, options?: AtomicWriteOptions): Promise<void>
  writeText(relPath: string, text: string, options?: AtomicWriteOptions): Promise<void>
  stat(relPath: string): Promise<WorkspaceEntryStat>
  list(relPath: string): Promise<readonly WorkspaceDirEntry[]>
  ensureDir(relPath: string): Promise<void>
  remove(relPath: string, options?: { readonly recursive?: boolean }): Promise<void>
  resolvePath(relPath: string): Promise<string>
}

export interface NativeFileInfo {
  readonly path: string
  readonly name: string
  readonly size: number
  readonly mtimeMs: number
}

export interface NativeSaveFileFilter {
  readonly name: string
  readonly extensions: readonly string[]
}

export interface NativeFilesBridge {
  pickMediaFiles(options?: { readonly multiple?: boolean }): Promise<readonly NativeFileInfo[]>
  pickDirectory(): Promise<string | null>
  pickSavePath(options?: {
    readonly defaultPath?: string
    readonly filters?: readonly NativeSaveFileFilter[]
  }): Promise<string | null>
  statPaths(paths: readonly string[]): Promise<Record<string, NativeFileInfo | null>>
  scanFolderForMedia(
    dirPath: string,
    fileNames: readonly string[],
  ): Promise<Record<string, NativeFileInfo>>
  mediaUrl(absPath: string): Promise<string>
  getPathForFile(file: File): string
}

export interface MediaProbeResult {
  readonly mediaType: string
  readonly mimeType: string
  readonly duration: number
  readonly width: number
  readonly height: number
  readonly fps: number
  readonly fpsNum: number
  readonly fpsDen: number
  readonly codec: string | null
  readonly bitrate: number
  readonly bitDepth: number | null
  readonly audioCodec: string | null
  readonly audioCodecSupported: boolean
  readonly audioSampleRate: number | null
  readonly audioChannels: number | null
  readonly droneModel: string | null
  readonly rotationDegrees: number
  readonly isVfr: boolean
  readonly frameRateIsConstant: boolean
  readonly minFps: number
  readonly maxFps: number
  readonly gopInterval: number
  readonly keyframeTimestamps: readonly number[]
}

export interface MediaFilmstripTile {
  readonly timestamp: number
  readonly width: number
  readonly height: number
  readonly url: string
}

export interface MediaProxyResult {
  readonly path: string
  readonly width: number
  readonly height: number
  readonly frames: number
  readonly bytes: number
  readonly codec: string
}

export interface MediaPipelineBridge {
  probe(absPath: string): Promise<MediaProbeResult>
  extractThumbnail(
    mediaId: string,
    absPath: string,
    atSeconds: number,
    width?: number,
    height?: number,
  ): Promise<string>
  extractFilmstrip(
    mediaId: string,
    absPath: string,
    timestamps: readonly number[],
    tileWidth?: number,
    tileHeight?: number,
  ): Promise<readonly MediaFilmstripTile[]>
  generateProxy(
    mediaId: string,
    sourcePath: string,
    onProgress?: (progress: number) => void,
  ): Promise<MediaProxyResult>
  cancelProxy(mediaId: string): Promise<void>
  hasProxy(mediaId: string): Promise<string | null>
  deleteProxy(mediaId: string): Promise<void>
  setPreviewProxies(proxies: Record<string, string>): Promise<void>
  extractWaveform?(absPath: string, samplesPerSecond?: number): Promise<MediaWaveformResult>
  renderProjectFrame?(
    projectJson: string,
    frame: number,
    mediaFiles?: Record<string, string>,
  ): Promise<string>
}

export type ScopeModeId =
  | 'waveform-rgb'
  | 'waveform-r'
  | 'waveform-g'
  | 'waveform-b'
  | 'waveform-luma'
  | 'parade'
  | 'vectorscope'
  | 'histogram-rgb'
  | 'histogram-r'
  | 'histogram-g'
  | 'histogram-b'
  | 'histogram-luma'
  | 'quad'

export interface ScopeConfigureOptions {
  enabled: boolean
  mode: ScopeModeId
  intensity?: number
}

export interface ScopeEngineFrame {
  readonly mode: string
  /** Opens the `1024x512` BGRA scope texture as a `VideoFrame`; caller must call `.close()`. */
  open(): VideoFrame
}

export interface ScopeStream {
  configure(options: ScopeConfigureOptions): void
  subscribe(onFrame: (frame: ScopeEngineFrame) => void): () => void
}

export interface RamCacheRange {
  readonly start: number
  readonly end: number
}

export interface RamCacheStatus {
  readonly cachedRanges: readonly RamCacheRange[]
  readonly cachedFrames: number
  readonly budgetBytes: number
  readonly usedBytes: number
  readonly active: boolean
  readonly state: string
  readonly currentFrame: number | null
  readonly rangeStart: number
  readonly rangeEnd: number
  readonly totalFrames: number
  readonly version: number
}

export interface EngineControl {
  /** Opens (or opens again) the engine on `project` at `revision` for a viewport box in CSS pixels and playback quality. */
  open(
    project: string,
    revision: number,
    width: number,
    height: number,
    devicePixelRatio: number,
    quality?: number,
    media?: Record<string, string>,
  ): Promise<StreamInfo & { generation: number }>
  /** Releases deferred native audio playback once the viewport presents the first prerolled video frame for `request`. */
  startAudio?(request: number, fromFrame?: number): Promise<void>
  /** Renders `[from, end)` silently into the native RAM Preview cache and returns the assigned request id. */
  ramPreview?(from: number, end?: number, request?: number): Promise<number>
  /** Returns the current native RAM Preview cache ranges and active job status. */
  getCacheStatus?(): Promise<RamCacheStatus>
  /** Clears all frames from the native RAM Preview cache. */
  clearRamCache?(): Promise<void>
  /** Closes the open project's playback, so the engine gives its memory back; the next `open` starts a new one. */
  close?(): Promise<void>
  /** Subscribes to throttled cache status changes emitted by the engine worker. */
  onCacheStatus?(listener: (status: RamCacheStatus) => void): () => void
}

export interface HostDiagnostics {
  record(kind: string, value: unknown): void
  log(line: string): void
  emit?(
    source: 'renderer' | 'presenter',
    event: string,
    data?: Record<string, unknown>,
    level?: 'info' | 'warn' | 'error',
  ): void
}

/**
 * The editor's document as the engine draws it. The editor's stores stay where they are (TypeScript, its undo stack
 * included); after an edit they send the engine what changed (`patchOf` in `@editor/ui`), with the revision the undo
 * stack is at, and the engine's frames say the revision they were drawn at. A patch the engine cannot apply is answered
 * by a snapshot.
 */
export interface DocumentPush {
  /** The whole project file (0.1.11's shape) at `revision`; `media` names the files of media ids it adds. */
  snapshot(project: string, revision: number, media?: Record<string, string>): void
  /** What changed since the last revision (`{ ops: [...] }`), at `revision` (later than every one before). */
  patch(patch: string, revision: number, media?: Record<string, string>): void
}

/**
 * The transport: the engine makes the frames, the viewport shows them. Requests are numbered in the order they are sent,
 * and a frame of an older request than the latest is never delivered (a play frame still on its way after a seek).
 */
export interface Playback {
  /**
   * Plays from frame `from`: the engine makes the frames ahead of the clock, the viewport plays them. `options` give
   * the out point (`end`, exclusive), the rate (`rate`, frames of the project a tick of its clock, as a fraction:
   * `{ num: 2, den: 1 }` twice as fast) and the loop (`loopFrom`, the in point the play goes back to at the out point).
   */
  play(from: number, options?: PlayOptions): void
  /** Stops: the engine makes no more frames; the viewport closes what it queued and keeps the last picture. */
  stop(): void
  /**
   * Shows frame `frame` alone (a scrub, or a paused seek): the engine makes it and the viewport draws it on arrival. Of
   * several seeks the engine has not reached yet, only the last is made.
   */
  seek(frame: number): void
}

export interface PlayOptions {
  end?: number
  rate?: { num: number; den: number }
  loopFrom?: number
}

/** The frames the engine makes for the viewport, in order. */
export interface FrameStream {
  /** What the stream holds. */
  info(): Promise<StreamInfo>
  /** Calls `onFrame` with each frame as it arrives; returns the function that stops it. */
  subscribe(onFrame: (frame: EngineFrame) => void): () => void
}

export interface StreamInfo {
  /** How many frames the stream will deliver. */
  frames: number
  /** The frames' size in pixels. */
  width: number
  height: number
  /** Frames a second, as a fraction (60000 / 1001). */
  rate: { num: number; den: number }
  /** How many frames the engine makes ahead of the clock: the viewport starts the clock once it holds this many. */
  preroll: number
}

/**
 * One frame from the engine. The viewport opens its picture at most once, during the `onFrame` call, and closes it
 * when done: the engine draws into that frame's memory again only after it is closed.
 */
export interface EngineFrame {
  /** The output frame's index, from 0. */
  readonly n: number
  /** The tick of the play it is due at, from 0 (a still's is 0): the viewport shows it a period after the tick before. */
  readonly tick: number
  /** The document's revision it was drawn at (M3; 0 before any). */
  readonly revision: number
  /** The number of the request that made it: a newer request's first frame replaces what the viewport queued. */
  readonly request: number
  /** True when the frame came directly from the native RAM Preview cache. */
  readonly fromCache?: boolean
  /** The frame's picture; valid only while `onFrame` runs, and closed by whoever opened it. */
  open(): VideoFrame
}
