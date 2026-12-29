import type { AudioTelemetry } from '@editor/host-bridge'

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

export interface NativeRamCacheStatus {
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

interface NativeViewportInfo {
  viewportKey: string
  width: number
  height: number
  ring: number
  pixelFormat: 'bgra' | 'rgbaf16'
  surfaceIds: number[]
}

interface NativeJournalStatus {
  exists: boolean
  recoverable: boolean
  baseRevision: number
  entryCount: number
  ignoredTruncatedTail: boolean
  error?: string | null
  divergentBackupPath?: string | null
  divergentBaseRevision?: number | null
  divergentEntryCount?: number | null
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

interface NativeSession {
  open(projectJson: string, media?: Record<string, string>): number
  openWithJournal(projectJson: string, journalPath: string, media?: Record<string, string>): number
  recoverJournal(journalPath: string, media?: Record<string, string>): number
  discardJournal(journalPath: string): boolean
  resetJournal?(journalPath: string): boolean
  applyCommand(commandJson: string, baseRevision?: number, media?: Record<string, string>): string
  undo(compositionId?: string): string
  redo(compositionId?: string): string
  undoDepth?(compositionId?: string): number
  redoDepth?(compositionId?: string): number
  historyDepths?(): Record<string, { undoDepth: number; redoDepth: number }>
  lastRecoveryNotice?(): {
    partialRecovery: boolean
    reason?: string | null
    quarantinedPath?: string | null
  } | null
  revision(): number
  projectJson(): string
  queryExpression?(requestJson: string): string
  setItemExtensionOverlay?(
    compositionId: string | undefined,
    itemId: string,
    key: string,
    valueJson?: string,
  ): void
  saveProject(destination: string, uiMetadataJson?: string, expectedBaseRevision?: number): number
  close(): void
}

export interface NativePlayback {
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
  playReverse?(from: number, speed: number, request?: number): number
  playSpan(from: number, end: number | undefined, rateNum: number, rateDen: number, repeat: number | undefined, request?: number): number
  release(slot: number, generation: number): void
  releaseScope(slot: number, generation: number): void
  stopForClose?(): void
  close(): void
  syncFromSession?(
    session: NativeSession,
    compositionId?: string,
    media?: Record<string, string>,
  ): void
  applyPreviewPatch?(
    session: NativeSession | undefined,
    patch: string,
    revision: number,
    compositionId?: string,
    media?: Record<string, string>,
  ): void
  previewCommand?(
    session: NativeSession,
    commandJson: string,
    compositionId?: string,
  ): void
  clearPreviewPatch?(
    session: NativeSession,
    compositionId?: string,
    media?: Record<string, string>,
  ): void
  documentSnapshot(project: string, revision: number, media?: Record<string, string>): void
  documentPatch(patch: string, revision: number, media?: Record<string, string>): void
  applyCommand?(commandJson: string, baseRevision?: number, media?: Record<string, string>): string
  undo?(compositionId?: string): string
  redo?(compositionId?: string): string
  revision?(): number
  projectJson?(): string
  saveProject?(destination: string): number
  openWithJournal?(projectJson: string, journalPath: string, media?: Record<string, string>): number
  recoverJournal?(journalPath: string, media?: Record<string, string>): number
  discardJournal?(journalPath: string): boolean
  attachViewport?(viewportKey: string, width: number, height: number, ring?: number): NativeViewportInfo
  detachViewport?(viewportKey: string): boolean
  viewports?(): NativeViewportInfo[]
  releaseViewport?(viewportKey: string, slot: number, generation: number): void
  setProxies(proxies: Record<string, string>): void
  setMonitorAudio(volume: number, muted: boolean): void
  setMixerLive(stripId: string, volumeDb?: number, pan?: number): void
  releaseMixerLive(stripId: string): void
  setCameraView?(optionsJson?: string | null): void
  setMulticamView?(specJson?: string | null): void
  startAudio(request: number, fromFrame?: number): void
  ramPreview(from: number, end: number | undefined, request?: number): number
  cacheStatus(): NativeRamCacheStatus
  clearRamCache(): void
  /** The native telemetry also says whether the clock is a reverse play's. */
  audioTelemetry(): AudioTelemetry & { readonly reverse: boolean }
}

interface NativeMediaViewerDescription {
  viewportKey: string
  mediaId: string
  path: string
  frames: number
  rateNum: number
  rateDen: number
  width: number
  height: number
  hasAudio: boolean
  renderWidth: number
  renderHeight: number
  ring: number
}

export interface NativeRenderQueue {
  snapshot(): Record<string, unknown>
  enqueue(req: Record<string, unknown>): Record<string, unknown>
  remove(jobId: string): boolean
  reorder(jobId: string, newIndex: number): boolean
  moveJob(jobId: string, delta: number): boolean
  setPaused(paused: boolean): void
  cancel(jobId: string): boolean
  retry(jobId: string): boolean
  clearCompleted(): number
  clearAll(): number
  subscribe(callback: (eventJson: string) => void): void
  close(): void
}

export interface NativeAudioPluginWindowHost {
  openWindow(
    stripId: string,
    slotId: string,
    pluginName: string,
    platform: string,
    handle: string,
    width?: number,
    height?: number,
    resizable?: boolean,
  ): Record<string, unknown>
  resizeWindow(stripId: string, slotId: string, width: number, height: number): Record<string, unknown>
  closeWindow(stripId: string, slotId: string): boolean
  closeAll(): number
  openCount(): number
  listWindows(): Record<string, unknown>[]
}

export interface EngineAddon {
  prewarmPlayback?(): void
  gpuDeviceLost?(): boolean
  EngineSession?: new () => NativeSession
  EngineRenderQueue?: new (storePath: string) => NativeRenderQueue
  AudioPluginWindowHost?: new () => NativeAudioPluginWindowHost
  openViewportForSession?(session: NativeSession, opts: Record<string, unknown>): NativePlayback
  openProject(description: Record<string, unknown>): NativePlayback
  openMediaViewer?(description: NativeMediaViewerDescription): NativePlayback
  checkJournal?(journalPath: string): NativeJournalStatus
  recoverJournalSnapshot?(journalPath: string): string
  discardJournal?(journalPath: string): boolean
  writeProjectJsonChecked?(
    destination: string,
    projectJson: string,
    expectedBaseRevision?: number,
  ): number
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
  songBeats(path: string, modelsRoot: string, runtimePath: string): Promise<string>
  sceneCuts(path: string): Promise<number[]>
  transcribeMedia(req: {
    jobId: string
    path: string
    modelsRoot: string
    runtimePath: string
    modelId: string
    language?: string
    allowOverBudget?: boolean
  }): Promise<string>
  transcribeProgress(jobId: string): { stage: string; progress: number } | null
  transcribeCancel(jobId: string): boolean
  transcribeReservation(modelId: string, seconds: number): { neededBytes: number; budgetBytes: number }
  subtitlesParse(text: string, format: string): { start: number; end: number; text: string }[]
  subtitlesWrite(cues: { start: number; end: number; text: string }[], format: string): string
  captionsForProject(
    projectJson: string,
    transcripts: { mediaId: string; transcriptJson: string }[],
  ): { start: number; end: number; text: string }[]
  transcriptPauses(
    transcriptJson: string,
    minGap: number,
    window?: { start: number; end: number },
  ): { start: number; end: number }[]
  visionModels(modelsRoot: string): unknown[]
  visionInstallPart(modelsRoot: string, modelId: string, fileName: string): void
  visionRemoveModel(modelsRoot: string, modelId: string): boolean
  exportCapabilities(): { codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }
  builtinColorConfigs(): string[]
  describeColorConfig(config: string): Record<string, unknown>
  startExport(req: Record<string, unknown>): string
  exportProgress(jobId: string): Record<string, unknown>
  cancelExport(jobId: string): boolean
  stabilizationMethods(): unknown[]
  probeStabilization(path: string): Promise<Record<string, unknown>>
  renderProjectFrame?(
    projectJson: string,
    frame: number,
    outPath: string,
    media?: Record<string, string>,
    requireProviders?: boolean,
    outputWidth?: number,
    outputHeight?: number,
  ): Promise<{ path: string; width: number; height: number; layers: number }>
  collectProjectFiles?(request: {
    projectJson: string
    destinationDir: string
    mode: string
    handleFrames?: number
    mediaFiles?: Record<string, string>
    extraSidecars?: string[]
  }): Record<string, unknown>
  computeShotColorMatch?(sourceRgba: Buffer, referenceRgba: Buffer): Record<string, unknown>
  audioPluginDefaultSearchPaths?(): string[]
  scanAudioPlugins?(
    extraDirs?: string[],
    includeDefaults?: boolean,
    outOfProcess?: boolean,
  ): Promise<Record<string, unknown>>
  probeAudioPlugin?(path: string, format?: string, outOfProcess?: boolean): unknown[]
  computeAudioPdc?(strips: unknown[]): Record<string, unknown>
  scanOfxPlugins?(
    extraDirs?: string[],
    includeDefaults?: boolean,
    outOfProcess?: boolean,
  ): Promise<Record<string, unknown>>
  listOfxPlugins?(): unknown[]
  getOfxPluginParams?(pluginId: string, bundlePath?: string): unknown[]
  reloadOfxPlugin?(instanceId: string): Record<string, unknown>
  ofxCrashEvents?(drain?: boolean): unknown[]
  validateWasmPlugin?(
    wasmPath: string,
    register?: boolean,
    maxMemoryBytes?: number,
    maxFuelPerFrame?: number,
  ): Record<string, unknown>
  listWasmPlugins?(): unknown[]
  importAeBridgeJson?(aeBridgeJson: string, projectNameOverride?: string): Record<string, unknown>
  interchangeExport?(
    projectJson: string,
    format: string,
    options?: Record<string, unknown>,
  ): { format: string; bytes: Buffer; warnings: unknown[] }
  interchangeImport?(
    bytes: Buffer,
    format: string,
    options?: Record<string, unknown>,
  ): Record<string, unknown>
  interchangeExportFile?(
    projectJson: string,
    outPath: string,
    format?: string,
    options?: Record<string, unknown>,
  ): unknown[]
  interchangeImportFile?(
    inPath: string,
    format?: string,
    options?: Record<string, unknown>,
  ): Record<string, unknown>
  syncMulticamAudio?(requestJson: string): Promise<string>
  syncMulticamTimecode?(requestJson: string): string
  multicamGridHitTest?(layout: string, nx: number, ny: number): number | null
  trackPoint?(requestJson: string): Promise<string>
  trackPlanar?(requestJson: string): Promise<string>
  trackMask?(requestJson: string): Promise<string>
  solveCameraTrack?(requestJson: string): Promise<string>
  computeGroundPlane?(requestJson: string): string
  rotoModelStatus?(modelsRoot: string): Record<string, unknown>
  rotoInstallModelPart?(modelsRoot: string, fileName: string): void
  rotoRemoveModel?(modelsRoot: string): boolean
  rotoPromptHash?(promptsJson: string): string
  rotoCapabilities?(): Record<string, unknown>
}

interface PendingSidecarEntry {
  path: string
  content: string
  overwrite: boolean
}

/** A media viewer's own playback; `generation` is minted by the host, so it never repeats across worker restarts. */
export interface Viewer {
  playback: NativePlayback
  generation: number
  openMs: number
  /** Open request received until the first frame was ready to send, or null before it. */
  firstFrameMs: number | null
  framesDelivered: number
}

export interface WorkerState {
  session: NativeSession | null
  playback: NativePlayback | null
  playbackStopping: boolean
  activeCompositionId: string | null
  /** The newest preview not drawn yet: it waits for the messages behind it, so a burst costs one update. */
  pendingPreview: { commandJson: string; compositionId?: string } | null
  generation: number
  connectedAt: number
  lastCacheVersion: number
  lastCacheActive: boolean
  cachePollTimer: ReturnType<typeof setInterval> | null
  renderQueue: NativeRenderQueue | null
  renderQueueStorePath: string | null
  audioPluginWindowHost: NativeAudioPluginWindowHost | null
  sidecarPersistSeq: number
  pendingRenderQueueSidecars: Map<string, PendingSidecarEntry>
  viewers: Map<string, Viewer>
}

export type WorkerReply = (payload: Record<string, unknown>) => void

export interface WorkerContext {
  readonly addon: EngineAddon
  readonly port: Electron.ParentPort
  readonly state: WorkerState
}

export function createWorkerState(): WorkerState {
  return {
    session: null,
    playback: null,
    playbackStopping: false,
    activeCompositionId: null,
    pendingPreview: null,
    generation: 0,
    connectedAt: 0,
    lastCacheVersion: -1,
    lastCacheActive: false,
    cachePollTimer: null,
    renderQueue: null,
    renderQueueStorePath: null,
    audioPluginWindowHost: null,
    sidecarPersistSeq: 0,
    pendingRenderQueueSidecars: new Map(),
    viewers: new Map(),
  }
}
