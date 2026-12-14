export {
  classifySessionError,
  EDITOR_COMMAND_OPS,
  EngineRefusalError,
  isRevisionConflictError,
  isTransportSessionError,
  isViewportKey,
  ProjectionError,
  RevisionConflictError,
  stripSessionErrorPrefix,
  TransportTimeoutError,
  VIEWPORT_KEYS,
  WorkerExitedError,
} from './session'
export type {
  AnimatorPropertiesSpecCommand,
  AttachedCaptionCommand,
  AudioPluginFormatName,
  AudioPluginSlotCommand,
  AutomationLaneName,
  AutomationPointCommand,
  Camera3dPatchCommand,
  CameraDofPatchCommand,
  ChangeKind,
  ChannelStripDspCommand,
  ChannelStripDspPatchCommand,
  ChannelTargetCommand,
  ColorManagement,
  CommandPropertyValue, CompositionHistoryDepth,
  CompressorConfigCommand,
  CropPatch,
  DeEsserConfigCommand,
  DspProcessorKindName,
  DuplicateItemSpecCommand,
  EditNewTrack,
  EditorCommand,
  EditorCommandOp,
  EffectParamValue,
  EqBandTypeName,
  EvaluatedItemAtFrame,
  EvaluatedTransformSnapshot,
  ExpressionControlKindName,
  ExpressionDiagnostic,
  ExpressionReport,
  ExpressionReportValue,
  ExtrusionMaterialSpecCommand,
  ExtrusionSettingsSpecCommand,
  GroundPlaneSpawnKindCommand,
  GroundPlaneSpawnSpecCommand,
  JournalStatus,
  Light3dPatchCommand,
  LimiterConfigCommand,
  LoudnessNormalizerConfigCommand,
  MaskTrackCurve,
  MaskTrackSample,
  MotionBlurPatch,
  MoveItemTargetCommand,
  MulticamAngleCommand,
  MulticamAudioModeCommand,
  MulticamSyncMethodName,
  NewLayerKind,
  NewLayerSpec,
  NewTransitionSpec,
  NoiseGateConfigCommand,
  ParametricEqBandConfigCommand,
  ParametricEqConfigCommand,
  PlanarQuad,
  PlanarTrackConfigCommand,
  PlanarTrackCurve,
  PlanarTrackSample,
  PointTrackBindTargetCommand,
  PointTrackConfigCommand,
  PointTrackCurve,
  PointTrackSourceCommand,
  PromotedControlCommand,
  RateStretchRippleModeCommand,
  RateStretchTargetCommand,
  SessionBridge,
  SessionDelta,
  SessionError,
  SessionErrorKind,
  SessionRecoveredEvent,
  SessionSnapshot,
  SolvedCameraKeyframeCommand,
  SpeedEaseName,
  SpeedEaseSliceCommand,
  SpeedKeyCommand,
  SplitCutCommand,
  TemplateControlValue,
  TextAnimatorSpecCommand,
  TextPathSpecCommand,
  TextPathVertexSpecCommand,
  TextSelectorSpecCommand,
  TrackDirectionName,
  TrackPathVertex,
  TrackPointSample,
  Transform3dPatchCommand,
  TransformPatch,
  TransitionPropertyValueCommand,
  TwoPointSample,
  TwoPointTrackCurve,
  ViewportAttachment,
  ViewportFrame,
  ViewportKey,
  ViewportStreamBridge,
  VoiceIsolationConfigCommand,
} from './session'
import type {
  MaskTrackCurve,
  MulticamSyncMethodName,
  PlanarQuad,
  PlanarTrackConfigCommand,
  PlanarTrackCurve,
  PointTrackConfigCommand,
  PointTrackCurve,
  SessionBridge,
  TrackDirectionName,
  TrackPathVertex,
  TwoPointTrackCurve,
  ViewportKey,
  ViewportStreamBridge,
} from './session'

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
  readonly audioPlugins?: AudioPluginsBridge
  readonly plugins?: PluginsBridge
  readonly interchange?: InterchangeBridge
  readonly multicam?: MulticamBridge
  readonly tracker?: TrackerBridge
  readonly roto?: RotoBridge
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
  /** Alpha channel delivery mode for alpha-capable codecs (`prores_4444`, `vp9`, `png`, `exr`). */
  readonly alphaMode?: 'none' | 'straight' | 'premultiplied'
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

export interface ShotColorMatchResult {
  readonly slopeR: number
  readonly slopeG: number
  readonly slopeB: number
  readonly offsetR: number
  readonly offsetG: number
  readonly offsetB: number
  readonly powerR: number
  readonly powerG: number
  readonly powerB: number
  readonly saturation: number
  readonly lift: readonly number[]
  readonly gamma: readonly number[]
  readonly gain: readonly number[]
  readonly sourceLumaMean: number
  readonly referenceLumaMean: number
  readonly sampleCount: number
}

export interface ColorBridge {
  /** The built-in OpenColorIO configs, by their versioned `ocio://` URIs. */
  builtinConfigs(): Promise<readonly string[]>
  describeConfig(config: string): Promise<ColorConfigDescription>
  /** Native Rust CDL/lift-gamma-gain shot color match over RGBA8 pixel buffers. */
  computeShotColorMatch?(sourceRgba: Uint8Array, referenceRgba: Uint8Array): Promise<ShotColorMatchResult>
}

export interface NativeRenderQueueJobSpec {
  readonly name: string
  readonly projectId?: string
  readonly projectJson: string
  readonly mediaFiles: Record<string, string>
  readonly outPath: string
  readonly codec: string
  readonly audioCodec: string
  readonly alphaMode?: 'none' | 'straight' | 'premultiplied'
  readonly hdr?: 'pq' | 'hlg'
  readonly width?: number
  readonly height?: number
  readonly bitsPerPixel?: number
  readonly bitRate?: number
  readonly audioBitRate?: number
  readonly fromFrame?: number
  readonly toFrame?: number
  readonly overwrite?: boolean
  /** Optional absolute path for a sidecar `.srt` written atomically when the job completes. */
  readonly sidecarSrtPath?: string
  /** Optional SRT file body written beside `outPath` (or to `sidecarSrtPath`) when the job completes. */
  readonly sidecarSrtContent?: string
}

export interface NativeRenderQueueJob {
  readonly id: string
  readonly name: string
  readonly projectId?: string | null
  readonly outPath: string
  readonly codec: string
  readonly audioCodec: string
  readonly alphaMode: string
  readonly hdr?: string | null
  readonly width?: number | null
  readonly height?: number | null
  readonly fromFrame?: number | null
  readonly toFrame?: number | null
  readonly status: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled' | string
  readonly doneFrames: number
  readonly totalFrames: number
  readonly progress: number
  readonly fps: number
  readonly elapsedMs: number
  readonly etaMs?: number | null
  readonly bytes: number
  readonly error?: string | null
  readonly createdAtMs: number
  readonly startedAtMs?: number | null
  readonly finishedAtMs?: number | null
}

export interface NativeRenderQueueSnapshot {
  readonly version: number
  readonly paused: boolean
  readonly activeJobId?: string | null
  readonly jobs: readonly NativeRenderQueueJob[]
}

export interface NativeRenderQueueBridge {
  snapshot(): Promise<NativeRenderQueueSnapshot>
  list?(): Promise<readonly NativeRenderQueueJob[]>
  enqueue(spec: NativeRenderQueueJobSpec): Promise<NativeRenderQueueJob>
  remove(jobId: string): Promise<boolean>
  reorder(jobId: string, newIndex: number): Promise<boolean>
  moveJob(jobId: string, delta: number): Promise<boolean>
  pause?(): Promise<void>
  resume?(): Promise<void>
  setPaused(paused: boolean): Promise<void>
  cancel(jobId: string): Promise<boolean>
  retry(jobId: string): Promise<boolean>
  clearCompleted(): Promise<number>
  clearAll(): Promise<number>
  subscribe?(listener: (snapshot: NativeRenderQueueSnapshot) => void): () => void
}

export interface ExportBridge {
  capabilities(): Promise<ExportCapabilities>
  start(request: ExportJobRequest): Promise<string>
  progress(jobId: string): Promise<ExportProgress>
  cancel(jobId: string): Promise<boolean>
  readonly renderQueue?: NativeRenderQueueBridge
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
  /** Active dynamics gain reduction in dB (`>= 0`, 0 when idle). */
  readonly gainReductionDb?: number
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

export interface CheckedProjectWriteOptions extends AtomicWriteOptions {
  readonly expectedBaseRevision?: number
}

export interface WorkspaceProjectChangeEvent {
  readonly projectId: string
  readonly mtimeMs: number
  readonly size: number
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
  writeProjectJsonChecked?(
    relPath: string,
    text: string,
    options?: CheckedProjectWriteOptions,
  ): Promise<void>
  stat(relPath: string): Promise<WorkspaceEntryStat>
  list(relPath: string): Promise<readonly WorkspaceDirEntry[]>
  ensureDir(relPath: string): Promise<void>
  remove(relPath: string, options?: { readonly recursive?: boolean }): Promise<void>
  resolvePath(relPath: string): Promise<string>
  watchProject?(
    projectId: string,
    listener: (event: WorkspaceProjectChangeEvent) => void,
  ): () => void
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

export interface WriteBinaryFileResult {
  readonly ok: true
  readonly bytesWritten: number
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
  /** Writes raw bytes atomically (temp file + rename) to a validated absolute destination path. */
  writeBinaryFile(destPath: string, data: Uint8Array): Promise<WriteBinaryFileResult>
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

export type CameraViewPresetName =
  | 'activeCamera'
  | 'active'
  | 'top'
  | 'bottom'
  | 'front'
  | 'back'
  | 'left'
  | 'right'
  | 'customView1'
  | 'custom1'
  | 'customView2'
  | 'custom2'
  | 'customView3'
  | 'custom3'

export interface CameraViewOrbit {
  readonly yawDeg: number
  readonly pitchDeg: number
  readonly distance: number
  readonly target?: readonly [number, number, number]
  readonly panX?: number
  readonly panY?: number
}

export interface CameraViewOptions {
  /** Canonical 3D camera view preset matching Rust `CameraViewPreset::from_str_id`. */
  readonly viewPreset?: CameraViewPresetName
  /** Alias for `viewPreset`. */
  readonly preset?: CameraViewPresetName
  /** Interactive orbit/pan/dolly override for custom 3D views (`CustomView1`..`CustomView3`). */
  readonly customOrbit?: CameraViewOrbit | null
  /** Alias for `customOrbit`. */
  readonly orbit?: CameraViewOrbit | null
  /** Renders the ActiveCamera frustum, light cones, and world origin axes in non-active views. */
  readonly showCameraWireframe?: boolean
  /** Alias for `showCameraWireframe`. */
  readonly wireframe?: boolean
}

export interface MulticamViewSpec {
  readonly layout: '2x2' | '3x3' | null
  readonly enabled?: boolean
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
  /** Updates the 3D multi-camera viewport preset, orbit, and wireframe overlay (`null` resets to active camera). */
  setCameraView?(options: CameraViewOptions | null): Promise<void>
  /** Enables or disables live GPU multicam grid compositing (`2x2` / `3x3`; `null` disables). */
  setMulticamView?(spec: MulticamViewSpec | null): Promise<void>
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

// ---------------------------------------------------------------------------
// Out-of-process Audio Plugins (CLAP / VST3 / AU) & Native Plugin Windows
// ---------------------------------------------------------------------------

export interface AudioPluginParamInfo {
  readonly id: number
  readonly name: string
  readonly min: number
  readonly max: number
  readonly defaultValue: number
  readonly unit: string
  readonly automatable: boolean
}

export interface AudioPluginDescriptor {
  readonly id: string
  readonly name: string
  readonly vendor: string
  readonly version: string
  readonly format: string
  readonly path: string
  readonly category: string
  readonly hasGui: boolean
  readonly initialLatencySamples: number
  readonly parameters: readonly AudioPluginParamInfo[]
}

export interface AudioPluginScanReport {
  readonly plugins: readonly AudioPluginDescriptor[]
  readonly scannedPaths: readonly string[]
  readonly failedPaths: readonly string[]
  readonly elapsedMs: number
}

export interface AudioPluginScanOptions {
  readonly extraDirs?: readonly string[]
  readonly includeDefaults?: boolean
  readonly outOfProcess?: boolean
}

export interface AudioPluginProbeOptions {
  readonly format?: string
  readonly outOfProcess?: boolean
}

export interface PdcStripInput {
  readonly insertLatencySamples: number
  readonly output?: number | null
  readonly sendTargets: readonly number[]
}

export interface PdcStripPlan {
  readonly inputArrivalSamples: number
  readonly outputLatencySamples: number
  readonly outputDelaySamples: number
  readonly sendDelaysSamples: readonly number[]
}

export interface PdcPlan {
  readonly strips: readonly PdcStripPlan[]
  readonly masterLatencySamples: number
}

export type NativePluginWindowPlatform = 'win32Hwnd' | 'cocoaNsView'

export interface AudioPluginWindowOpenRequest {
  readonly stripId: string
  readonly slotId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly width?: number
  readonly height?: number
  readonly resizable?: boolean
}

export interface AudioPluginWindowState {
  readonly windowId: string
  readonly stripId: string
  readonly slotId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly platform: NativePluginWindowPlatform
  readonly nativeHandle: string
  readonly width: number
  readonly height: number
  readonly resizable: boolean
}

export interface AudioPluginsBridge {
  defaultSearchPaths(): Promise<readonly string[]>
  scan(options?: AudioPluginScanOptions): Promise<AudioPluginScanReport>
  probe(path: string, options?: AudioPluginProbeOptions): Promise<readonly AudioPluginDescriptor[]>
  computePdc(strips: readonly PdcStripInput[]): Promise<PdcPlan>
  openWindow(request: AudioPluginWindowOpenRequest): Promise<AudioPluginWindowState>
  resizeWindow(
    stripId: string,
    slotId: string,
    width: number,
    height: number,
  ): Promise<AudioPluginWindowState | null>
  closeWindow(stripId: string, slotId: string): Promise<boolean>
  closeAllWindows?(): Promise<number>
  listWindows(): Promise<readonly AudioPluginWindowState[]>
  onWindowClosed?(listener: (info: { readonly stripId: string; readonly slotId: string }) => void): () => void
}

// ---------------------------------------------------------------------------
// OpenFX 1.5, Sandboxed Wasmtime Plugins & After Effects Bridge Import
// ---------------------------------------------------------------------------

export interface OfxGpuSupport {
  readonly metal: boolean
  readonly cuda: boolean
  readonly opencl: boolean
  readonly opengl: boolean
}

export interface OfxParamDescriptorInfo {
  readonly name: string
  readonly label: string
  readonly scriptName: string
  readonly hint: string
  readonly paramType: string
  readonly parentGroup?: string | null
  readonly defaultJson?: string | null
  readonly min?: number | null
  readonly max?: number | null
  readonly displayMin?: number | null
  readonly displayMax?: number | null
  readonly increment?: number | null
  readonly choices: readonly string[]
  readonly animatable: boolean
  readonly secret: boolean
  readonly enabled: boolean
}

export interface OfxPluginDescriptorInfo {
  readonly id: string
  readonly name: string
  readonly grouping: string
  readonly description: string
  readonly version: string
  readonly apiVersion: number
  readonly bundlePath: string
  readonly supportedContexts: readonly string[]
  readonly gpu: OfxGpuSupport
  readonly parameters: readonly OfxParamDescriptorInfo[]
  readonly builtin: boolean
}

export interface OfxScanReportInfo {
  readonly plugins: readonly OfxPluginDescriptorInfo[]
  readonly scannedPaths: readonly string[]
  readonly failedPaths: readonly string[]
  readonly elapsedMs: number
}

export interface OfxCrashEventInfo {
  readonly instanceId: string
  readonly layerId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly reason: string
  readonly crashCount: number
  readonly exitCode?: number | null
  readonly timestampMs: number
}

export interface OfxReloadResult {
  readonly instanceId: string
  readonly reloaded: boolean
}

export interface WasmParamDescriptorInfo {
  readonly name: string
  readonly label: string
  readonly paramType: string
  readonly defaultJson?: string | null
  readonly min?: number | null
  readonly max?: number | null
  readonly step?: number | null
  readonly animatable: boolean
}

export interface WasmSandboxGuaranteesInfo {
  readonly zeroFilesystem: boolean
  readonly zeroNetwork: boolean
  readonly zeroImports: boolean
  readonly maxMemoryBytes: number
  readonly maxFuelPerFrame: number
}

export interface WasmPluginDescriptorInfo {
  readonly id: string
  readonly name: string
  readonly version: string
  readonly author: string
  readonly description: string
  readonly kind: string
  readonly abiVersion: number
  readonly sha256: string
  readonly byteLen: number
  readonly sandbox: WasmSandboxGuaranteesInfo
  readonly parameters: readonly WasmParamDescriptorInfo[]
  readonly builtin: boolean
}

export interface AeUnsupportedEffectInfo {
  readonly compName: string
  readonly layerId: string
  readonly layerName: string
  readonly effectName: string
  readonly matchName: string
}

export interface AeImportWarningInfo {
  readonly code: string
  readonly severity: 'info' | 'warning' | string
  readonly trackId?: string | null
  readonly clipId?: string | null
  readonly message: string
}

export interface AeImportReportInfo {
  readonly projectName: string
  readonly aeBridgeVersion: string
  readonly afterEffectsVersion: string
  readonly compositionsImported: number
  readonly layersImported: number
  readonly layers3d: number
  readonly nullLayers: number
  readonly textLayers: number
  readonly shapeLayers: number
  readonly adjustmentLayers: number
  readonly masksImported: number
  readonly camerasImported: number
  readonly lightsImported: number
  readonly keyframesImported: number
  readonly expressionsImported: number
  readonly expressionControlsImported: number
  readonly unsupportedEffects: readonly AeUnsupportedEffectInfo[]
  readonly warnings: readonly AeImportWarningInfo[]
}

export interface AeBridgeImportResult {
  readonly projectJson: string
  readonly report: AeImportReportInfo
}

export interface OfxScanOptions {
  readonly extraDirs?: readonly string[]
  readonly includeDefaults?: boolean
  readonly outOfProcess?: boolean
}

export interface WasmValidateOptions {
  readonly register?: boolean
  readonly maxMemoryBytes?: number
  readonly maxFuelPerFrame?: number
}

export interface PluginsBridge {
  scanOfxPlugins(options?: OfxScanOptions): Promise<OfxScanReportInfo>
  listOfxPlugins(): Promise<readonly OfxPluginDescriptorInfo[]>
  getOfxPluginParams(pluginId: string, bundlePath?: string): Promise<readonly OfxParamDescriptorInfo[]>
  reloadOfxPlugin(instanceId: string): Promise<OfxReloadResult>
  ofxCrashEvents(drain?: boolean): Promise<readonly OfxCrashEventInfo[]>
  validateWasmPlugin(wasmPath: string, options?: WasmValidateOptions): Promise<WasmPluginDescriptorInfo>
  listWasmPlugins(): Promise<readonly WasmPluginDescriptorInfo[]>
  importAeBridgeJson(aeBridgeJson: string, projectNameOverride?: string): Promise<AeBridgeImportResult>
}

// ---------------------------------------------------------------------------
// Editorial Timeline Interchange (OTIO / FCPXML 1.10 / EDL / AAF)
// ---------------------------------------------------------------------------

export type InterchangeFormatName = 'otio' | 'fcpxml' | 'edl' | 'aaf'

export interface InterchangeWarningInfo {
  readonly code: string
  readonly severity: 'info' | 'warning' | string
  readonly trackId?: string | null
  readonly clipId?: string | null
  readonly message: string
}

export interface InterchangeOptionsInfo {
  readonly name?: string
  readonly defaultWidth?: number
  readonly defaultHeight?: number
  readonly defaultFps?: number
  readonly dropFrame?: boolean
  readonly sampleRate?: number
  readonly includeEmbeddedAudio?: boolean
}

export interface InterchangeExportResult {
  readonly format: string
  readonly bytes: Uint8Array
  readonly warnings: readonly InterchangeWarningInfo[]
}

export interface InterchangeImportResult {
  readonly format: string
  readonly name: string
  readonly projectJson: string
  readonly warnings: readonly InterchangeWarningInfo[]
}

export interface InterchangeBridge {
  export(
    projectJson: string,
    format: InterchangeFormatName | string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeExportResult>
  import(
    bytes: Uint8Array,
    format: InterchangeFormatName | string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeImportResult>
  exportFile(
    projectJson: string,
    outPath: string,
    format?: InterchangeFormatName | string,
    options?: InterchangeOptionsInfo,
  ): Promise<readonly InterchangeWarningInfo[]>
  importFile(
    inPath: string,
    format?: InterchangeFormatName | string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeImportResult>
}

// ---------------------------------------------------------------------------
// Multicam Sync & Grid Hit-Test
// ---------------------------------------------------------------------------

export interface SyncMulticamAudioRequest {
  readonly mediaPaths: readonly string[]
  readonly timelineFps: number
  readonly referenceIndex?: number
}

export interface TimecodeAngleInput {
  readonly timecode: string
  readonly fps?: number | null
}

export interface SyncMulticamTimecodeRequest {
  readonly angles: readonly TimecodeAngleInput[]
  readonly timelineFps: number
  readonly referenceIndex?: number
}

export interface MulticamSyncAngleResult {
  readonly angleIndex: number
  readonly offsetFrames: number
  readonly offsetSeconds: number
  readonly confidence: number
}

export interface MulticamSyncResult {
  readonly method: MulticamSyncMethodName
  readonly referenceIndex: number
  readonly offsets: readonly MulticamSyncAngleResult[]
  readonly elapsedMs: number
}

export type MulticamGridLayoutName = '2x2' | '3x3' | string

export interface MulticamBridge {
  syncAudio(request: SyncMulticamAudioRequest): Promise<MulticamSyncResult>
  syncTimecode(request: SyncMulticamTimecodeRequest): Promise<MulticamSyncResult>
  gridHitTest(layout: MulticamGridLayoutName, nx: number, ny: number): Promise<number | null>
}

// ---------------------------------------------------------------------------
// 2D Point / Planar / Mask Tracking & 3D Camera Tracking
// ---------------------------------------------------------------------------

export interface TrackPointRequest {
  readonly mediaPath: string
  readonly startFrame: number
  readonly endFrame: number
  readonly referenceFrame: number
  readonly position: readonly [number, number]
  readonly secondaryPosition?: readonly [number, number] | null
  readonly direction?: TrackDirectionName
  readonly config?: Partial<PointTrackConfigCommand>
}

export interface TrackPlanarRequest {
  readonly mediaPath: string
  readonly startFrame: number
  readonly endFrame: number
  readonly referenceFrame: number
  readonly quad: PlanarQuad
  readonly direction?: TrackDirectionName
  readonly config?: Partial<PlanarTrackConfigCommand>
}

export interface TrackMaskRequest {
  readonly mediaPath: string
  readonly startFrame: number
  readonly endFrame: number
  readonly referenceFrame: number
  readonly vertices: readonly TrackPathVertex[]
  readonly direction?: TrackDirectionName
  readonly config?: Partial<PlanarTrackConfigCommand>
}

export type CameraFocalLengthMode =
  | { readonly mode: 'auto' }
  | { readonly mode: 'fixedMm'; readonly focalLengthMm: number }
  | { readonly mode: 'fixedPx'; readonly focalLengthPx: number }

export interface CameraSolveConfigInput {
  readonly focalMode?: CameraFocalLengthMode
  readonly filmSizeMm?: number
  readonly maxFeatures?: number
  readonly gridCols?: number
  readonly gridRows?: number
  readonly pyramidLevels?: number
  readonly kltRadius?: number
  readonly forwardBackwardThresholdPx?: number
  readonly minZncc?: number
  readonly reseedInterval?: number
  readonly maxBaIterations?: number
  readonly huberDeltaPx?: number
  readonly initialFocalPxHint?: number | null
}

export interface SolveCameraTrackRequest {
  readonly mediaPath: string
  readonly startFrame: number
  readonly endFrame: number
  readonly config?: CameraSolveConfigInput
}

export interface SolvedCameraPose {
  readonly frame: number
  readonly position: readonly [number, number, number]
  readonly orientation: readonly [number, number, number]
  readonly rotationW2c: readonly [number, number, number, number, number, number, number, number, number]
  readonly translationW2c: readonly [number, number, number]
  readonly reprojectionRmsPx: number
  readonly inlierCount: number
}

export interface TrackObservation2D {
  readonly frame: number
  readonly position: readonly [number, number]
  readonly reprojectionErrorPx: number
}

export interface SolvedTrackPoint3D {
  readonly id: number
  readonly position: readonly [number, number, number]
  readonly meanReprojectionErrorPx: number
  readonly observations: readonly TrackObservation2D[]
}

export interface CameraSolveResult {
  readonly width: number
  readonly height: number
  readonly startFrame: number
  readonly focalLengthPx: number
  readonly focalLengthMm: number
  readonly filmSizeMm: number
  readonly principalPoint: readonly [number, number]
  readonly rmsReprojectionErrorPx: number
  readonly extractedTrackCount: number
  readonly poses: readonly SolvedCameraPose[]
  readonly points3d: readonly SolvedTrackPoint3D[]
  readonly estimatedMemoryBytes: number
}

export interface PlaneTargetTransform {
  readonly position: readonly [number, number, number]
  readonly orientation: readonly [number, number, number]
  readonly scale: readonly [number, number, number]
}

export interface GroundPlaneFit {
  readonly origin: readonly [number, number, number]
  readonly normal: readonly [number, number, number]
  readonly right: readonly [number, number, number]
  readonly up: readonly [number, number, number]
  readonly forward: readonly [number, number, number]
  readonly planeRmsError: number
  readonly null3d: PlaneTargetTransform
  readonly text3d: PlaneTargetTransform
  readonly shadowCatcher: PlaneTargetTransform
}

export interface GroundPlaneAlignment {
  readonly plane: GroundPlaneFit
  readonly worldScale: number
  readonly alignedSolve: CameraSolveResult
}

export interface ComputeGroundPlaneRequest {
  readonly solve: CameraSolveResult
  readonly pointIds?: readonly number[]
  readonly selectedPoints?: readonly (readonly [number, number, number])[]
  readonly targetWorldDistance?: number | null
  readonly alignSolve?: boolean
}

export interface TrackerBridge {
  trackPoint(request: TrackPointRequest): Promise<PointTrackCurve | TwoPointTrackCurve>
  trackPlanar(request: TrackPlanarRequest): Promise<PlanarTrackCurve>
  trackMask(request: TrackMaskRequest): Promise<MaskTrackCurve>
  solveCameraTrack(request: SolveCameraTrackRequest): Promise<CameraSolveResult>
  computeGroundPlane(request: ComputeGroundPlaneRequest): Promise<GroundPlaneAlignment | GroundPlaneFit>
}

// ---------------------------------------------------------------------------
// Roto (SAM 2.1 ONNX Model Store) & Pluggable Inpaint Capabilities
// ---------------------------------------------------------------------------

export interface RotoModelFileInfo {
  readonly name: string
  readonly url: string
  readonly sha256: string
  readonly bytes: number
}

export interface RotoModelStatus {
  readonly id: string
  readonly label: string
  readonly licence: string
  readonly installed: boolean
  readonly missing: readonly string[]
  readonly downloadBytes: number
  readonly installedBytes: number
  readonly path: string
  readonly files: readonly RotoModelFileInfo[]
}

export interface RotoCapabilities {
  readonly defaultModelId: string
  readonly customRotoProviderId?: string | null
  readonly inpaintProviderId?: string | null
  readonly inpaintProviderName?: string | null
  readonly inpaintProviderRemote: boolean
}

export interface RotoBridge {
  modelStatus(): Promise<RotoModelStatus>
  installModelPart(fileName: string): Promise<void>
  removeModel(): Promise<boolean>
  promptHash(promptsJson: string): Promise<string>
  capabilities(): Promise<RotoCapabilities>
}
