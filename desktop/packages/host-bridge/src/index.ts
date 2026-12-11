export {
  classifySessionError,
  EngineRefusalError,
  isTransportSessionError,
  isViewportKey,
  ProjectionError,
  stripSessionErrorPrefix,
  TransportTimeoutError,
  VIEWPORT_KEYS,
  WorkerExitedError,
} from './session'
export type {
  AutomationLaneName,
  AutomationPointCommand,
  ChangeKind,
  ColorManagement,
  ChannelTargetCommand,
  CommandPropertyValue,
  CropPatch,
  EditNewTrack,
  EditorCommand,
  EvaluatedItemAtFrame,
  EvaluatedTransformSnapshot,
  ExpressionControlKindName,
  ExpressionDiagnostic,
  ExpressionReport,
  ExpressionReportValue,
  JournalStatus,
  NewLayerKind,
  NewLayerSpec,
  NewTransitionSpec,
  PromotedControlCommand,
  SessionBridge,
  SessionDelta,
  SessionError,
  SessionErrorKind,
  SessionRecoveredEvent,
  SessionSnapshot,
  TemplateControlValue,
  TransformPatch,
  ViewportAttachment,
  ViewportFrame,
  ViewportKey,
  ViewportStreamBridge,
} from './session'
import type { SessionBridge, ViewportKey, ViewportStreamBridge } from './session'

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

export interface HostBridge {
  readonly frames: FrameStream
  readonly playback: Playback
  readonly document: DocumentPush
  readonly session?: SessionBridge
  readonly viewports?: ViewportStreamBridge
  readonly viewers?: MediaViewerBridge
  readonly engine?: EngineControl
  readonly scopes?: ScopeStream
  readonly workspace?: WorkspaceBridge
  readonly files?: NativeFilesBridge
  readonly media?: MediaPipelineBridge
  readonly audio?: AudioBridge
  readonly export?: ExportBridge
  readonly stabilization?: StabilizationBridge
  readonly color?: ColorBridge
  readonly shell?: ShellBridge
  readonly cloudAuth?: CloudAuthBridge
  readonly ai?: AiBridge
  readonly captions?: CaptionsBridge
  readonly projectCollect?: ProjectCollectBridge
  readonly secondMonitor?: SecondMonitorBridge
  readonly diagnostics?: HostDiagnostics
}

export type ProjectCollectMode = 'full' | 'trimmed'

export interface ProjectCollectRequest {
  readonly projectJson: string
  readonly destinationDir: string
  readonly mode: ProjectCollectMode
  readonly handleFrames?: number
  readonly mediaFiles?: Record<string, string>
  readonly extraSidecars?: readonly string[]
}

export interface ProjectCollectManifestEntry {
  readonly id: string
  readonly kind: 'media' | 'lut' | 'ocio' | 'shadow' | 'sidecar' | string
  readonly sourcePath: string
  readonly relativePath: string
  readonly bytes: number
  readonly sha256: string
  readonly trimmed: boolean
  readonly handleFrames: number
  readonly trimStartFrame?: number | null
  readonly trimEndFrame?: number | null
  readonly trimOffsetFrames: number
}

export interface ProjectCollectSummary {
  readonly destinationDir: string
  readonly projectPath: string
  readonly manifestPath: string
  readonly mode: ProjectCollectMode
  readonly handleFrames: number
  readonly totalBytes: number
  readonly collectedCount: number
  readonly trimmedCount: number
  readonly entries: readonly ProjectCollectManifestEntry[]
}

export interface ProjectCollectBridge {
  collect(request: ProjectCollectRequest): Promise<ProjectCollectSummary>
}

export interface DisplayBounds {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
}

export interface TransmitDisplayInfo {
  readonly id: number
  readonly label: string
  readonly primary: boolean
  readonly bounds: DisplayBounds
  readonly scaleFactor: number
  readonly internal: boolean
}

export interface SecondMonitorState {
  readonly open: boolean
  readonly displayId: number | null
  readonly fullscreen: boolean
  readonly displays: readonly TransmitDisplayInfo[]
}

export interface SecondMonitorOpenOptions {
  readonly displayId?: number
  readonly fullscreen?: boolean
}

export interface SecondMonitorBridge {
  listDisplays(): Promise<readonly TransmitDisplayInfo[]>
  getState(): Promise<SecondMonitorState>
  open(options?: SecondMonitorOpenOptions): Promise<SecondMonitorState>
  close(): Promise<SecondMonitorState>
  toggle(options?: SecondMonitorOpenOptions): Promise<SecondMonitorState>
  onStateChange(listener: (state: SecondMonitorState) => void): () => void
}

/** A speech-to-text model the native engine offers (pinned files, SHA-256 checked on install). */
export interface TranscriptionModel {
  readonly id: string
  readonly label: string
  readonly licence: string
  readonly installed: boolean
  /** Bytes of every file of the model (the download size). */
  readonly downloadBytes: number
  /** Bytes of the files already installed. */
  readonly installedBytes: number
}

export interface ModelDownloadProgress {
  readonly modelId: string
  readonly receivedBytes: number
  readonly totalBytes: number
}

export interface TranscribeRequest {
  readonly jobId: string
  readonly absPath: string
  readonly modelId: string
  /** ISO 639-1 code; `undefined` or `'auto'` detects the language from the first 30 s. */
  readonly language?: string
  /** Transcribe although the memory budget cannot grant the reservation (the user chose to proceed). */
  readonly allowOverBudget?: boolean
}

export interface TranscribeProgress {
  readonly stage: 'decoding' | 'loading' | 'transcribing'
  /** Fraction of the transcribing stage, 0 to 1. */
  readonly progress: number
}

/** A span of source media time in seconds. */
export interface SourceSpan {
  readonly start: number
  readonly end: number
}

export interface NativeTranscriptWord {
  readonly text: string
  readonly start: number
  readonly end: number
  readonly confidence?: number
}

export interface NativeTranscriptSegment {
  readonly text: string
  readonly start: number
  readonly end: number
  readonly words: readonly NativeTranscriptWord[]
}

/** The engine's transcript of a media file; every time is seconds of source media. */
export interface NativeTranscript {
  readonly language?: string
  readonly segments: readonly NativeTranscriptSegment[]
  /** Stretches where the audio is quiet, measured when the file was transcribed. */
  readonly silences?: readonly SourceSpan[]
}

/** Memory a transcription reserves and the budget that grants it, in bytes. */
export interface MemoryReservation {
  readonly neededBytes: number
  readonly budgetBytes: number
}

/**
 * The reservation carried by a `transcribe` rejection when the memory budget cannot grant it (the engine fails with
 * `over budget: {"neededBytes":..,"budgetBytes":..}`), or `null` for any other error.
 */
export function parseOverBudget(error: unknown): MemoryReservation | null {
  const message = error instanceof Error ? error.message : String(error)
  const match = /over budget: (\{[^}]*\})/.exec(message)
  if (!match) return null
  try {
    const parsed = JSON.parse(match[1]!) as Partial<MemoryReservation>
    return typeof parsed.neededBytes === 'number' && typeof parsed.budgetBytes === 'number'
      ? { neededBytes: parsed.neededBytes, budgetBytes: parsed.budgetBytes }
      : null
  } catch {
    return null
  }
}

/** Local speech to text in the native engine. Nothing here touches the network except `downloadModel`. */
export interface AiBridge {
  models(): Promise<readonly TranscriptionModel[]>
  /** Downloads the model's pinned files, verifies each SHA-256 and installs it; refuses (and deletes) a mismatch. */
  downloadModel(modelId: string, onProgress?: (progress: ModelDownloadProgress) => void): Promise<void>
  cancelModelDownload(modelId: string): Promise<void>
  removeModel(modelId: string): Promise<boolean>
  /** What transcribing `seconds` of audio with the model would reserve, and the budget's grant. */
  reservation(modelId: string, seconds: number): Promise<MemoryReservation>
  /**
   * Rejects with a message containing `cancelled` after `cancelTranscription(jobId)`, `model missing` when the model
   * is not installed, and `over budget: {...}` (see `parseOverBudget`) when the budget cannot grant the reservation.
   */
  transcribe(request: TranscribeRequest, onProgress?: (progress: TranscribeProgress) => void): Promise<NativeTranscript>
  cancelTranscription(jobId: string): Promise<void>
  /**
   * The transcript's pauses of at least `minGapSeconds`: the quiet part of each gap between words (the whole gap when
   * the transcript has no measured `silences`), and before the first and after the last word inside `window`, the
   * source span a clip plays, when given. Source seconds; the engine's `Transcript::pauses`.
   */
  pauses(transcript: NativeTranscript, minGapSeconds: number, window?: SourceSpan): Promise<readonly SourceSpan[]>
}

export type SubtitleFileFormat = 'srt' | 'vtt' | 'ass'

/** One caption, in seconds. */
export interface SubtitleCue {
  readonly start: number
  readonly end: number
  readonly text: string
}

/** SRT, WebVTT and ASS files, read and written by the native engine. */
export interface CaptionsBridge {
  /** Asks for a `.srt`, `.vtt` or `.ass` file and parses it; `null` when the user cancels. */
  openFile(): Promise<{
    readonly path: string
    readonly format: SubtitleFileFormat
    readonly cues: readonly SubtitleCue[]
  } | null>
  /** The transcripts' words as the open session's main timeline plays them: timeline seconds, cut parts left out. */
  forTimeline(
    transcripts: readonly { readonly mediaId: string; readonly transcript: NativeTranscript }[],
  ): Promise<readonly SubtitleCue[]>
  /** Asks where to save, writes the cues in `format`, and returns the path; `null` when the user cancels. */
  saveFile(cues: readonly SubtitleCue[], format: SubtitleFileFormat, defaultName?: string): Promise<string | null>
  /**
   * Writes the cues as SRT beside the video at absolute `videoPath`: `<name>.srt`, or `<name> (2).srt` and so on when
   * that file exists (an existing file is never replaced). Returns the path written.
   */
  writeBeside(cues: readonly SubtitleCue[], videoPath: string): Promise<string>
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
  /** Export the colour-managed project as HDR through its HDR view: 10-bit HEVC (`hevc_main10`) tagged BT.2020 PQ or HLG. */
  readonly hdr?: 'pq' | 'hlg'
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
  /** The working format the frames were drawn in: the project's, or `float16` where the GPU cannot filter 32-bit float. */
  readonly workingFormat?: 'float16' | 'float32'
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

export interface ColorDisplay {
  readonly name: string
  readonly views: readonly string[]
}

/** What an OpenColorIO config offers a project's colour management settings. */
export interface ColorConfigDescription {
  /** The config as asked: a built-in's versioned `ocio://` URI or a `.ocio` file's absolute path. */
  readonly config: string
  /** Its scene-referred colour spaces: the working-space choices. */
  readonly workingSpaces: readonly string[]
  readonly displays: readonly ColorDisplay[]
  /** HDR viewing and PQ export can use it (it has the `Rec.2100-PQ - Display` space and display). */
  readonly pq: boolean
  /** HLG export can use it (it has the `Rec.2100-HLG - Display` space and display). */
  readonly hlg: boolean
}

export interface ColorBridge {
  /** The built-in OpenColorIO configs, by their versioned `ocio://` URIs. */
  builtinConfigs(): Promise<readonly string[]>
  describeConfig(config: string): Promise<ColorConfigDescription>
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
  /** Every mixer strip: root tracks, then submix buses, in signal order. */
  readonly strips: readonly AudioStripTelemetry[]
  readonly loudness: AudioLoudness
  /** The output device's rate and channel count; 0 when headless. */
  readonly outputRate: number
  readonly outputChannels: number
}

/** A mixer strip's level after its fader and pan over the last mixed block. */
export interface AudioStripTelemetry {
  readonly id: string
  readonly peakL: number
  readonly peakR: number
  readonly rmsL: number
  readonly rmsR: number
  /** BS.1770 loudness (LUFS) since playback started from a new position; absent until measurable. */
  readonly momentary?: number
  readonly shortTerm?: number
  readonly integrated?: number
  /** The fader (dB) and pan (-1 to 1) the strip last played at, automation and live moves included. */
  readonly volumeDb: number
  readonly pan: number
}

/** The master's BS.1770 loudness (LUFS) and maximum true-peak (dB TP); absent until measurable. */
export interface AudioLoudness {
  readonly momentary?: number
  readonly shortTerm?: number
  readonly integrated?: number
  readonly momentaryMax?: number
  readonly shortTermMax?: number
  readonly truePeakDb?: number
}

/** What telemetry reads while nothing plays or no engine is open. */
export const EMPTY_AUDIO_TELEMETRY: AudioTelemetry = {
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
  /**
   * Plays a fader (`volumeDb`) or pan move on a mixer strip before the command that commits it; the strip
   * follows it, smoothed, until `releaseMixerLive`, then hands back to its committed values.
   */
  setMixerLive?(stripId: string, volumeDb?: number, pan?: number): void
  releaseMixerLive?(stripId: string): void
}

/** Keyed viewport streams that show one media file on their own native playback, independent of the program. */
export type MediaViewerKey = Extract<ViewportKey, 'source' | 'trim-in' | 'trim-out'>

export interface MediaViewerSpec {
  readonly mediaId: string
  /** Absolute path of the media file on disk. */
  readonly path: string
  /** Source frame count at `rate`. */
  readonly frames: number
  /** Source frame rate. */
  readonly rate: { num: number; den: number }
  /**
   * Source picture size in pixels. Both 0 for audio-only media (with `hasAudio`): the viewer plays the sound and
   * draws a cleared 2x2 picture per frame, which keeps the presenter's clock.
   */
  readonly width: number
  readonly height: number
  readonly hasAudio: boolean
  /** Backing-pixel size the engine draws at (the monitor's fitted size, never above the source size). */
  readonly renderWidth: number
  readonly renderHeight: number
}

export interface MediaViewerInfo extends StreamInfo {
  readonly viewportKey: MediaViewerKey
  readonly mediaId: string
  readonly generation: number
  /** Engine-side open time: request received until the native playback is ready to draw. */
  readonly openMs: number
}

export interface MediaViewerTelemetry extends AudioTelemetry {
  /** True while reverse audio scrub is running; `frame` then follows the reverse audio clock. */
  readonly reverse: boolean
}

export interface MediaViewerBridge {
  open(key: MediaViewerKey, spec: MediaViewerSpec): Promise<MediaViewerInfo>
  close(key: MediaViewerKey): Promise<void>
  info(key: MediaViewerKey): Promise<MediaViewerInfo | null>
  /** Forward playback; `options.rate` above 1 shuttles with varispeed audio. */
  play(key: MediaViewerKey, from: number, options?: PlayOptions): void
  /** Reverse shuttle from `from` at `speed` (1, 2 or 4 times real time) with reverse audio scrub. */
  playReverse(key: MediaViewerKey, from: number, speed: number): void
  stop(key: MediaViewerKey): void
  seek(key: MediaViewerKey, frame: number): void
  /** Warm the viewer's frame cache over `[from, end)` (trim edges, scrub windows). */
  warm(key: MediaViewerKey, from: number, end: number): void
  startAudio(key: MediaViewerKey, request: number, fromFrame?: number): Promise<void>
  setMonitor(key: MediaViewerKey, volume: number, muted: boolean): void
  telemetry(key: MediaViewerKey): Promise<MediaViewerTelemetry>
  subscribe(key: MediaViewerKey, onFrame: (frame: EngineFrame) => void): () => void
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
  /** One existing file, limited to `filters` when given; `null` when the user cancels. */
  pickOpenFile(options?: { readonly filters?: readonly NativeSaveFileFilter[] }): Promise<string | null>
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
  open(
    project: string,
    revision: number,
    width: number,
    height: number,
    devicePixelRatio: number,
    quality?: number,
    media?: Record<string, string>,
    journalPath?: string,
    compositionId?: string | null,
    /** Open the HDR view: an extended-range ring that a colour-managed project with a PQ display renders into. */
    hdr?: boolean,
  ): Promise<StreamInfo & { generation: number }>
  startAudio?(request: number, fromFrame?: number): Promise<void>
  ramPreview?(from: number, end?: number, request?: number): Promise<number>
  getCacheStatus?(): Promise<RamCacheStatus>
  clearRamCache?(): Promise<void>
  close?(): Promise<void>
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

export interface DocumentPush {
  snapshot(project: string, revision: number, media?: Record<string, string>): void
  patch(patch: string, revision: number, media?: Record<string, string>): void
  clearPreviewPatch?(compositionId?: string): void
}

export interface Playback {
  play(from: number, options?: PlayOptions): void
  /**
   * Reverse shuttle from `from` at `speed` (1, 2 or 4 times real time) with reverse audio scrub. It ends by itself at
   * frame 0, or on the next play, seek or stop.
   */
  playReverse?(from: number, speed: number): void
  stop(): void
  seek(frame: number): void
}

export interface PlayOptions {
  end?: number
  rate?: { num: number; den: number }
  loopFrom?: number
}

export interface FrameStream {
  info(): Promise<StreamInfo>
  subscribe(onFrame: (frame: EngineFrame) => void): () => void
  subscribeViewport?(viewportKey: ViewportKey, onFrame: (frame: EngineFrame) => void): () => void
}

export interface StreamInfo {
  frames: number
  width: number
  height: number
  rate: { num: number; den: number }
  preroll: number
  /** The frames are extended-range (`rgbaf16`, extended sRGB): the viewport presents them on an HDR canvas. */
  hdr?: boolean
}

export interface EngineFrame {
  readonly viewportKey?: ViewportKey
  readonly n: number
  readonly tick: number
  readonly revision: number
  readonly request: number
  readonly fromCache?: boolean
  open(): VideoFrame
}
