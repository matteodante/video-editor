import type {
  AeBridgeImportResult,
  AudioPluginDescriptor,
  AudioPluginProbeOptions,
  AudioPluginScanOptions,
  AudioPluginScanReport,
  CameraSolveResult,
  ComputeGroundPlaneRequest,
  GroundPlaneAlignment,
  GroundPlaneFit,
  InterchangeExportResult,
  InterchangeImportResult,
  InterchangeOptionsInfo,
  InterchangeWarningInfo,
  MaskTrackCurve,
  MulticamSyncResult,
  NativeRenderQueueJob,
  NativeRenderQueueJobSpec,
  NativeRenderQueueSnapshot,
  OfxCrashEventInfo,
  OfxParamDescriptorInfo,
  OfxPluginDescriptorInfo,
  OfxReloadResult,
  OfxScanOptions,
  OfxScanReportInfo,
  PdcPlan,
  PdcStripInput,
  PlanarTrackCurve,
  PointTrackCurve,
  RotoCapabilities,
  RotoModelStatus,
  ShotColorMatchResult,
  SolveCameraTrackRequest,
  SyncMulticamAudioRequest,
  SyncMulticamTimecodeRequest,
  TrackMaskRequest,
  TrackPlanarRequest,
  TrackPointRequest,
  TwoPointTrackCurve,
  WasmPluginDescriptorInfo,
  WasmValidateOptions,
} from '@editor/host-bridge'
import { EngineHostMediaRpc } from './engine-host-media-rpc'

export class EngineHostBridgeRpc extends EngineHostMediaRpc {
  async renderQueueSnapshot(): Promise<NativeRenderQueueSnapshot> {
    const res = await this.request(
      { type: 'renderQueueSnapshot', storePath: this.options.renderQueueStorePath },
      15000,
    )
    return res.snapshot as NativeRenderQueueSnapshot
  }

  async renderQueueEnqueue(spec: NativeRenderQueueJobSpec): Promise<NativeRenderQueueJob> {
    const res = await this.request(
      { type: 'renderQueueEnqueue', storePath: this.options.renderQueueStorePath, spec },
      30000,
    )
    return res.job as NativeRenderQueueJob
  }

  async renderQueueRemove(jobId: string): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueRemove', storePath: this.options.renderQueueStorePath, jobId },
      10000,
    )
    return Boolean(res.removed)
  }

  async renderQueueReorder(jobId: string, newIndex: number): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueReorder', storePath: this.options.renderQueueStorePath, jobId, newIndex },
      10000,
    )
    return Boolean(res.reordered)
  }

  async renderQueueMoveJob(jobId: string, delta: number): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueMoveJob', storePath: this.options.renderQueueStorePath, jobId, delta },
      10000,
    )
    return Boolean(res.moved)
  }

  async renderQueueSetPaused(paused: boolean): Promise<void> {
    await this.request(
      { type: 'renderQueueSetPaused', storePath: this.options.renderQueueStorePath, paused },
      10000,
    )
  }

  async renderQueueCancel(jobId: string): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueCancel', storePath: this.options.renderQueueStorePath, jobId },
      10000,
    )
    return Boolean(res.cancelled)
  }

  async renderQueueRetry(jobId: string): Promise<boolean> {
    const res = await this.request(
      { type: 'renderQueueRetry', storePath: this.options.renderQueueStorePath, jobId },
      10000,
    )
    return Boolean(res.retried)
  }

  async renderQueueClearCompleted(): Promise<number> {
    const res = await this.request(
      { type: 'renderQueueClearCompleted', storePath: this.options.renderQueueStorePath },
      10000,
    )
    return Number(res.cleared ?? 0)
  }

  async renderQueueClearAll(): Promise<number> {
    const res = await this.request(
      { type: 'renderQueueClearAll', storePath: this.options.renderQueueStorePath },
      10000,
    )
    return Number(res.cleared ?? 0)
  }

  async computeShotColorMatch(
    sourceRgba: Uint8Array,
    referenceRgba: Uint8Array,
  ): Promise<ShotColorMatchResult> {
    const res = await this.request({ type: 'computeShotColorMatch', sourceRgba, referenceRgba }, 30000)
    return res.result as ShotColorMatchResult
  }

  async audioPluginDefaultSearchPaths(): Promise<readonly string[]> {
    const res = await this.request({ type: 'audioPluginDefaultSearchPaths' }, 10000)
    return Array.isArray(res.paths) ? (res.paths as string[]) : []
  }

  async scanAudioPlugins(options?: AudioPluginScanOptions): Promise<AudioPluginScanReport> {
    const res = await this.request(
      {
        type: 'scanAudioPlugins',
        extraDirs: options?.extraDirs ? [...options.extraDirs] : undefined,
        includeDefaults: options?.includeDefaults,
        outOfProcess: options?.outOfProcess,
      },
      120000,
    )
    return res.report as AudioPluginScanReport
  }

  async probeAudioPlugin(
    pluginPath: string,
    options?: AudioPluginProbeOptions,
  ): Promise<readonly AudioPluginDescriptor[]> {
    const res = await this.request(
      {
        type: 'probeAudioPlugin',
        path: pluginPath,
        format: options?.format,
        outOfProcess: options?.outOfProcess,
      },
      30000,
    )
    return Array.isArray(res.plugins) ? (res.plugins as AudioPluginDescriptor[]) : []
  }

  async computeAudioPdc(strips: readonly PdcStripInput[]): Promise<PdcPlan> {
    const res = await this.request({ type: 'computeAudioPdc', strips: [...strips] }, 10000)
    return res.plan as PdcPlan
  }

  async audioPluginOpenWindow(params: {
    readonly stripId: string
    readonly slotId: string
    readonly pluginName: string
    readonly platform: string
    readonly handle: string
    readonly width?: number
    readonly height?: number
    readonly resizable?: boolean
  }): Promise<{ width: number; height: number; resizable: boolean }> {
    const res = await this.request({ type: 'audioPluginOpenWindow', ...params }, 15000)
    const rec = (res.record ?? {}) as Record<string, unknown>
    return {
      width: Number(rec.width ?? params.width ?? 800),
      height: Number(rec.height ?? params.height ?? 520),
      resizable: Boolean(rec.resizable ?? params.resizable ?? true),
    }
  }

  async audioPluginResizeWindow(params: {
    readonly stripId: string
    readonly slotId: string
    readonly width: number
    readonly height: number
  }): Promise<void> {
    await this.request({ type: 'audioPluginResizeWindow', ...params }, 10000)
  }

  async audioPluginCloseWindow(params: { readonly stripId: string; readonly slotId: string }): Promise<boolean> {
    const res = await this.request({ type: 'audioPluginCloseWindow', ...params }, 10000)
    return Boolean(res.closed)
  }

  async audioPluginListWindows(): Promise<readonly Record<string, unknown>[]> {
    const res = await this.request({ type: 'audioPluginListWindows' }, 10000)
    return Array.isArray(res.windows) ? (res.windows as Record<string, unknown>[]) : []
  }

  async scanOfxPlugins(options?: OfxScanOptions): Promise<OfxScanReportInfo> {
    const res = await this.request(
      {
        type: 'scanOfxPlugins',
        extraDirs: options?.extraDirs ? [...options.extraDirs] : undefined,
        includeDefaults: options?.includeDefaults,
        outOfProcess: options?.outOfProcess,
      },
      120000,
    )
    return res.report as OfxScanReportInfo
  }

  async listOfxPlugins(): Promise<readonly OfxPluginDescriptorInfo[]> {
    const res = await this.request({ type: 'listOfxPlugins' }, 15000)
    return Array.isArray(res.plugins) ? (res.plugins as OfxPluginDescriptorInfo[]) : []
  }

  async getOfxPluginParams(
    pluginId: string,
    bundlePath?: string,
  ): Promise<readonly OfxParamDescriptorInfo[]> {
    const res = await this.request({ type: 'getOfxPluginParams', pluginId, bundlePath }, 30000)
    return Array.isArray(res.params) ? (res.params as OfxParamDescriptorInfo[]) : []
  }

  async reloadOfxPlugin(instanceId: string): Promise<OfxReloadResult> {
    const res = await this.request({ type: 'reloadOfxPlugin', instanceId }, 15000)
    return res.result as OfxReloadResult
  }

  async ofxCrashEvents(drain?: boolean): Promise<readonly OfxCrashEventInfo[]> {
    const res = await this.request({ type: 'ofxCrashEvents', drain }, 10000)
    return Array.isArray(res.events) ? (res.events as OfxCrashEventInfo[]) : []
  }

  async validateWasmPlugin(
    wasmPath: string,
    options?: WasmValidateOptions,
  ): Promise<WasmPluginDescriptorInfo> {
    const res = await this.request(
      {
        type: 'validateWasmPlugin',
        wasmPath,
        register: options?.register,
        maxMemoryBytes: options?.maxMemoryBytes,
        maxFuelPerFrame: options?.maxFuelPerFrame,
      },
      30000,
    )
    return res.plugin as WasmPluginDescriptorInfo
  }

  async listWasmPlugins(): Promise<readonly WasmPluginDescriptorInfo[]> {
    const res = await this.request({ type: 'listWasmPlugins' }, 15000)
    return Array.isArray(res.plugins) ? (res.plugins as WasmPluginDescriptorInfo[]) : []
  }

  async importAeBridgeJson(
    aeBridgeJson: string,
    projectNameOverride?: string,
  ): Promise<AeBridgeImportResult> {
    const res = await this.request({ type: 'importAeBridgeJson', aeBridgeJson, projectNameOverride }, 60000)
    return res.result as AeBridgeImportResult
  }

  async interchangeExport(
    projectJson: string,
    format: string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeExportResult> {
    const res = await this.request({ type: 'interchangeExport', projectJson, format, options }, 60000)
    const raw = res.result as { format: string; bytes: Uint8Array | Buffer | number[]; warnings: InterchangeWarningInfo[] }
    const bytes =
      raw.bytes instanceof Uint8Array
        ? raw.bytes
        : new Uint8Array(raw.bytes)
    return { format: raw.format, bytes, warnings: raw.warnings ?? [] }
  }

  async interchangeImport(
    bytes: Uint8Array,
    format: string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeImportResult> {
    const res = await this.request({ type: 'interchangeImport', bytes, format, options }, 60000)
    return res.result as InterchangeImportResult
  }

  async interchangeExportFile(
    projectJson: string,
    outPath: string,
    format?: string,
    options?: InterchangeOptionsInfo,
  ): Promise<readonly InterchangeWarningInfo[]> {
    const res = await this.request(
      { type: 'interchangeExportFile', projectJson, outPath, format, options },
      60000,
    )
    return Array.isArray(res.warnings) ? (res.warnings as InterchangeWarningInfo[]) : []
  }

  async interchangeImportFile(
    inPath: string,
    format?: string,
    options?: InterchangeOptionsInfo,
  ): Promise<InterchangeImportResult> {
    const res = await this.request({ type: 'interchangeImportFile', inPath, format, options }, 60000)
    return res.result as InterchangeImportResult
  }

  async syncMulticamAudio(request: SyncMulticamAudioRequest): Promise<MulticamSyncResult> {
    const res = await this.request(
      { type: 'syncMulticamAudio', requestJson: JSON.stringify(request) },
      180000,
    )
    return res.result as MulticamSyncResult
  }

  async syncMulticamTimecode(request: SyncMulticamTimecodeRequest): Promise<MulticamSyncResult> {
    const res = await this.request(
      { type: 'syncMulticamTimecode', requestJson: JSON.stringify(request) },
      30000,
    )
    return res.result as MulticamSyncResult
  }

  async multicamGridHitTest(layout: string, nx: number, ny: number): Promise<number | null> {
    const res = await this.request({ type: 'multicamGridHitTest', layout, nx, ny }, 10000)
    return typeof res.angle === 'number' ? res.angle : null
  }

  async trackPoint(request: TrackPointRequest): Promise<PointTrackCurve | TwoPointTrackCurve> {
    const res = await this.request({ type: 'trackPoint', requestJson: JSON.stringify(request) }, 600000)
    return res.curve as PointTrackCurve | TwoPointTrackCurve
  }

  async trackPlanar(request: TrackPlanarRequest): Promise<PlanarTrackCurve> {
    const res = await this.request({ type: 'trackPlanar', requestJson: JSON.stringify(request) }, 600000)
    return res.curve as PlanarTrackCurve
  }

  async trackMask(request: TrackMaskRequest): Promise<MaskTrackCurve> {
    const res = await this.request({ type: 'trackMask', requestJson: JSON.stringify(request) }, 600000)
    return res.curve as MaskTrackCurve
  }

  async solveCameraTrack(request: SolveCameraTrackRequest): Promise<CameraSolveResult> {
    const res = await this.request({ type: 'solveCameraTrack', requestJson: JSON.stringify(request) }, 600000)
    return res.result as CameraSolveResult
  }

  async computeGroundPlane(
    request: ComputeGroundPlaneRequest,
  ): Promise<GroundPlaneAlignment | GroundPlaneFit> {
    const res = await this.request({ type: 'computeGroundPlane', requestJson: JSON.stringify(request) }, 60000)
    return res.result as GroundPlaneAlignment | GroundPlaneFit
  }

  async rotoModelStatus(modelsRoot: string): Promise<RotoModelStatus> {
    const res = await this.request({ type: 'rotoModelStatus', modelsRoot }, 15000)
    return res.status as RotoModelStatus
  }

  async rotoInstallModelPart(modelsRoot: string, fileName: string): Promise<void> {
    await this.request({ type: 'rotoInstallModelPart', modelsRoot, fileName }, 120000)
  }

  async rotoRemoveModel(modelsRoot: string): Promise<boolean> {
    const res = await this.request({ type: 'rotoRemoveModel', modelsRoot }, 30000)
    return Boolean(res.removed)
  }

  async rotoPromptHash(promptsJson: string): Promise<string> {
    const res = await this.request({ type: 'rotoPromptHash', promptsJson }, 10000)
    return String(res.hash ?? '')
  }

  async rotoCapabilities(): Promise<RotoCapabilities> {
    const res = await this.request({ type: 'rotoCapabilities' }, 10000)
    return res.capabilities as RotoCapabilities
  }
}
