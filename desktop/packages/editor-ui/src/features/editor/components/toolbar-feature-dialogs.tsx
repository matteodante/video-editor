import { lazy, memo, Suspense, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import type {
  AeImportReportInfo,
  EditorCommand,
  OfxParamDescriptorInfo,
  OfxPluginDescriptorInfo,
  OfxScanReportInfo,
  WasmPluginDescriptorInfo,
} from '@editor/host-bridge'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useSelectionStore } from '@/shared/state/selection'
import {
  importInterchangeDialog,
  type InterchangeDialogMode,
  type InterchangeExportOptions,
  type InterchangeFormat,
  type InterchangeImportOptions,
  type InterchangeTransferResult,
  type InterchangeWarning,
} from '@/features/editor/deps/export-contract'
import {
  addEffect,
  useItemsStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import {
  AeImportSummaryDialog,
  OfxPluginManagerDialog,
  WasmPluginInstallDialog,
  buildInitialOfxParamMap,
  ofxEffectTypeKey,
  serializeOfxParamForSession,
  type AeImportReport,
  type OfxParamDescriptor,
  type OfxParamType,
  type OfxParamValue,
  type OfxPluginDescriptor,
  type OfxScanReport,
  type WasmParamType,
  type WasmPluginDescriptor,
} from '@/features/plugins'
import {
  MulticamSyncDialog,
  useMulticamStore,
  type CreateMulticamSequenceCommand,
  type MulticamAngle,
  type MulticamSyncMethod,
} from '@/features/multicam'

const LazyTimelineInterchangeDialog = lazy(() =>
  importInterchangeDialog().then((mod) => ({ default: mod.TimelineInterchangeDialog })),
)

const FORMAT_EXTENSION: Record<InterchangeFormat, string> = {
  otio: 'otio',
  fcpxml: 'fcpxml',
  edl: 'edl',
  aaf: 'aaf',
}

function normalizeOfxParamType(raw: string): OfxParamType {
  switch (raw) {
    case 'double':
    case 'int':
    case 'boolean':
    case 'rgba':
    case 'rgb':
    case 'double2d':
    case 'choice':
    case 'string':
    case 'group':
      return raw
    default:
      return 'double'
  }
}

function parseOfxDefaultValue(
  paramType: OfxParamType,
  rawJson?: string | null,
): OfxParamValue | null {
  if (!rawJson) return null
  try {
    const parsed: unknown = JSON.parse(rawJson)
    if (paramType === 'double' && typeof parsed === 'number') return { kind: 'double', value: parsed }
    if (paramType === 'int' && typeof parsed === 'number') return { kind: 'int', value: parsed }
    if (paramType === 'choice' && typeof parsed === 'number') return { kind: 'choice', value: parsed }
    if (paramType === 'boolean' && typeof parsed === 'boolean') return { kind: 'boolean', value: parsed }
    if (paramType === 'string' && typeof parsed === 'string') return { kind: 'string', value: parsed }
    if (
      paramType === 'rgba' &&
      Array.isArray(parsed) &&
      parsed.length >= 4 &&
      parsed.every((v) => typeof v === 'number')
    ) {
      return { kind: 'rgba', value: [parsed[0]!, parsed[1]!, parsed[2]!, parsed[3]!] }
    }
    if (
      paramType === 'rgb' &&
      Array.isArray(parsed) &&
      parsed.length >= 3 &&
      parsed.every((v) => typeof v === 'number')
    ) {
      return { kind: 'rgb', value: [parsed[0]!, parsed[1]!, parsed[2]!] }
    }
    if (
      paramType === 'double2d' &&
      Array.isArray(parsed) &&
      parsed.length >= 2 &&
      parsed.every((v) => typeof v === 'number')
    ) {
      return { kind: 'double2d', value: [parsed[0]!, parsed[1]!] }
    }
  } catch {
    return null
  }
  return null
}

function mapOfxParam(param: OfxParamDescriptorInfo): OfxParamDescriptor {
  const paramType = normalizeOfxParamType(param.paramType)
  return {
    name: param.name,
    label: param.label,
    scriptName: param.scriptName,
    hint: param.hint,
    paramType,
    parentGroup: param.parentGroup,
    defaultValue: parseOfxDefaultValue(paramType, param.defaultJson),
    min: param.min,
    max: param.max,
    displayMin: param.displayMin,
    displayMax: param.displayMax,
    increment: param.increment,
    choices: param.choices,
    animatable: param.animatable,
    secret: param.secret,
    enabled: param.enabled,
  }
}

function mapOfxDescriptor(info: OfxPluginDescriptorInfo): OfxPluginDescriptor {
  return {
    id: info.id,
    name: info.name,
    grouping: info.grouping,
    description: info.description,
    version: info.version,
    apiVersion: info.apiVersion,
    bundlePath: info.bundlePath,
    supportedContexts: info.supportedContexts,
    gpu: info.gpu,
    parameters: info.parameters.map(mapOfxParam),
    builtin: info.builtin,
  }
}

function mapOfxReport(info: OfxScanReportInfo): OfxScanReport {
  return {
    plugins: info.plugins.map(mapOfxDescriptor),
    scannedPaths: info.scannedPaths,
    failedPaths: info.failedPaths,
    elapsedMs: info.elapsedMs,
  }
}

function normalizeWasmParamType(raw: string): WasmParamType {
  if (raw === 'int' || raw === 'bool' || raw === 'color') return raw
  return 'float'
}

function mapWasmDescriptor(info: WasmPluginDescriptorInfo): WasmPluginDescriptor {
  return {
    id: info.id,
    name: info.name,
    version: info.version,
    author: info.author,
    description: info.description,
    kind: info.kind === 'generator' ? 'generator' : 'effect',
    abiVersion: info.abiVersion,
    sha256: info.sha256,
    byteLen: info.byteLen,
    sandbox: info.sandbox,
    parameters: info.parameters.map((p) => ({
      name: p.name,
      label: p.label,
      paramType: normalizeWasmParamType(p.paramType),
      defaultJson: p.defaultJson,
      min: p.min,
      max: p.max,
      step: p.step,
      animatable: p.animatable,
    })),
    builtin: info.builtin,
  }
}

function mapAeReport(info: AeImportReportInfo): AeImportReport {
  return {
    ...info,
    warnings: info.warnings.map((w) => ({
      code: w.code,
      severity: w.severity === 'info' ? 'info' : 'warning',
      trackId: w.trackId,
      clipId: w.clipId,
      message: w.message,
    })),
  }
}

function mapInterchangeWarnings(
  warnings: readonly {
    readonly code: string
    readonly severity: string
    readonly trackId?: string | null
    readonly clipId?: string | null
    readonly message: string
  }[],
): InterchangeWarning[] {
  return warnings.map((w) => ({
    code: w.code,
    severity: w.severity === 'info' ? 'info' : 'warning',
    trackId: w.trackId,
    clipId: w.clipId,
    message: w.message,
  }))
}

export interface ToolbarFeatureDialogsProps {
  project: {
    id: string
    name: string
    width: number
    height: number
    fps: number
  }
  interchangeMode: InterchangeDialogMode | null
  onCloseInterchange: () => void
  ofxManagerOpen: boolean
  onCloseOfxManager: () => void
  wasmCandidate: { path: string; plugin: WasmPluginDescriptor } | null
  onCloseWasmCandidate: () => void
  aeReport: AeImportReport | null
  onCloseAeReport: () => void
}

export const ToolbarFeatureDialogs = memo(function ToolbarFeatureDialogs({
  project,
  interchangeMode,
  onCloseInterchange,
  ofxManagerOpen,
  onCloseOfxManager,
  wasmCandidate,
  onCloseWasmCandidate,
  aeReport,
  onCloseAeReport,
}: ToolbarFeatureDialogsProps) {
  const { t } = useTranslation()
  const [ofxScanning, setOfxScanning] = useState(false)
  const [ofxDirectories, setOfxDirectories] = useState<string[]>([])
  const [ofxDisabledIds, setOfxDisabledIds] = useState<Set<string>>(() => new Set())
  const [ofxReport, setOfxReport] = useState<OfxScanReport | null>(null)
  const [wasmInstalling, setWasmInstalling] = useState(false)
  const [wasmError, setWasmError] = useState<string | null>(null)

  const multicamSyncOpen = useMulticamStore((s) => s.isSyncDialogOpen)
  const multicamSyncMethod = useMulticamStore((s) => s.syncMethod)
  const multicamSyncResult = useMulticamStore((s) => s.lastSyncResult)
  const multicamIsSyncing = useMulticamStore((s) => s.isSyncing)
  const multicamSyncError = useMulticamStore((s) => s.syncError)

  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const items = useItemsStore((s) => s.items)
  const tracks = useItemsStore((s) => s.tracks)
  const mediaById = useMediaLibraryStore((s) => s.mediaById)

  useEffect(() => {
    if (!ofxManagerOpen) return
    const bridge = getHostBridge()?.plugins
    if (!bridge) return
    let active = true
    void bridge
      .listOfxPlugins()
      .then((plugins) => {
        if (!active) return
        setOfxReport((prev) =>
          prev ?? {
            plugins: plugins.map(mapOfxDescriptor),
            scannedPaths: ofxDirectories,
            failedPaths: [],
            elapsedMs: 0,
          },
        )
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [ofxDirectories, ofxManagerOpen])

  const handleInterchangeExport = useCallback(
    async (options: InterchangeExportOptions): Promise<InterchangeTransferResult | null> => {
      const host = getHostBridge()
      if (!host?.interchange) {
        throw new Error(t('interchange.errors.engineUnavailable'))
      }
      const doc = useSessionStore.getState().lastCommittedDoc
      const projectJson = JSON.stringify(
        doc ?? {
          id: project.id,
          name: project.name,
          metadata: { width: project.width, height: project.height, fps: project.fps },
          timeline: { tracks, items },
        },
      )
      const ext = FORMAT_EXTENSION[options.format]
      const safeName = (options.name || project.name || 'timeline').replace(/[^A-Za-z0-9._-]+/g, '_')
      const savePath = await host.files?.pickSavePath({
        defaultPath: `${safeName}.${ext}`,
        filters: [{ name: options.format.toUpperCase(), extensions: [ext] }],
      })
      if (!savePath) return null
      const warnings = await host.interchange.exportFile(projectJson, savePath, options.format, {
        name: options.name,
        dropFrame: options.dropFrame,
        sampleRate: options.sampleRate,
        includeEmbeddedAudio: options.includeEmbeddedAudio,
      })
      return {
        format: options.format,
        path: savePath,
        name: options.name,
        warnings: mapInterchangeWarnings(warnings),
      }
    },
    [items, project.fps, project.height, project.id, project.name, project.width, t, tracks],
  )

  const handleInterchangeImport = useCallback(
    async (options: InterchangeImportOptions): Promise<InterchangeTransferResult | null> => {
      const host = getHostBridge()
      if (!host?.interchange || !host.files) {
        throw new Error(t('interchange.errors.engineUnavailable'))
      }
      const ext = FORMAT_EXTENSION[options.format]
      const openPath = await host.files.pickOpenFile({
        filters: [{ name: options.format.toUpperCase(), extensions: [ext] }],
      })
      if (!openPath) return null
      const result = await host.interchange.importFile(openPath, options.format, {
        defaultFps: options.defaultFps,
        defaultWidth: options.defaultWidth,
        defaultHeight: options.defaultHeight,
      })
      return {
        format: options.format,
        path: openPath,
        name: result.name,
        projectJson: result.projectJson,
        warnings: mapInterchangeWarnings(result.warnings),
      }
    },
    [t],
  )

  const handleScanOfx = useCallback(async () => {
    const bridge = getHostBridge()?.plugins
    if (!bridge) {
      setOfxReport({ plugins: [], scannedPaths: ofxDirectories, failedPaths: [], elapsedMs: 0 })
      return
    }
    setOfxScanning(true)
    try {
      const report = await bridge.scanOfxPlugins({
        extraDirs: ofxDirectories,
        includeDefaults: true,
        outOfProcess: true,
      })
      setOfxReport(mapOfxReport(report))
    } catch {
      setOfxReport({
        plugins: [],
        scannedPaths: ofxDirectories,
        failedPaths: ofxDirectories,
        elapsedMs: 0,
      })
    } finally {
      setOfxScanning(false)
    }
  }, [ofxDirectories])

  const handleAddOfxEffect = useCallback(
    (plugin: OfxPluginDescriptor) => {
      const targetId = selectedItemIds[0] ?? items.find((item) => item.type === 'video')?.id
      if (!targetId) {
        toast.info(t('plugins.manager.title'))
        return
      }
      const initial = buildInitialOfxParamMap(plugin)
      const serializedParams: Record<string, number | boolean | string> = {}
      for (const [k, v] of Object.entries(initial)) {
        serializedParams[k] = serializeOfxParamForSession(v)
      }
      addEffect(targetId, {
        type: 'gpu-effect',
        gpuEffectType: ofxEffectTypeKey(plugin.id),
        params: serializedParams,
      })
      toast.success(plugin.name)
    },
    [items, selectedItemIds, t],
  )

  const handleInstallWasm = useCallback(
    async (plugin: WasmPluginDescriptor) => {
      if (!wasmCandidate) return
      const bridge = getHostBridge()?.plugins
      if (!bridge) {
        setWasmError(t('interchange.errors.engineUnavailable'))
        return
      }
      setWasmInstalling(true)
      setWasmError(null)
      try {
        await bridge.validateWasmPlugin(wasmCandidate.path, { register: true })
        toast.success(plugin.name)
        onCloseWasmCandidate()
      } catch (err) {
        setWasmError(err instanceof Error ? err.message : String(err))
      } finally {
        setWasmInstalling(false)
      }
    },
    [onCloseWasmCandidate, t, wasmCandidate],
  )

  const multicamCandidateAngles = useMemo<MulticamAngle[]>(() => {
    const selectedVideo = items.filter(
      (item) => selectedItemIds.includes(item.id) && (item.type === 'video' || item.type === 'audio'),
    )
    const pool =
      selectedVideo.length >= 2
        ? selectedVideo
        : items.filter((item) => item.type === 'video' || item.type === 'audio')
    return pool.slice(0, 9).map((item, idx) => ({
      angleIndex: idx,
      label: item.label || `Cam ${idx + 1}`,
      mediaId: 'mediaId' in item && typeof item.mediaId === 'string' ? item.mediaId : item.id,
      sourceStartFrames: 'sourceStart' in item && typeof item.sourceStart === 'number' ? item.sourceStart : 0,
      syncOffsetFrames: 0,
      audioEnabled: true,
    }))
  }, [items, selectedItemIds])

  const handleRunMulticamSync = useCallback(
    async (method: MulticamSyncMethod) => {
      const store = useMulticamStore.getState()
      const bridge = getHostBridge()?.multicam
      if (!bridge) {
        store.setSyncResult(null, t('interchange.errors.engineUnavailable'))
        return
      }
      store.setSyncing(true)
      try {
        if (method === 'audio') {
          const mediaPaths = multicamCandidateAngles
            .map((angle) => mediaById[angle.mediaId]?.filePath)
            .filter((p): p is string => typeof p === 'string' && p.length > 0)
          if (mediaPaths.length < 2) {
            store.setSyncResult(null, t('multicam.syncDialog.needTwoAngles'))
            return
          }
          const result = await bridge.syncAudio({
            mediaPaths,
            timelineFps: project.fps,
            referenceIndex: 0,
          })
          store.setSyncResult({
            method: result.method,
            referenceIndex: result.referenceIndex,
            offsets: [...result.offsets],
            elapsedMs: result.elapsedMs,
          })
        } else if (method === 'timecode') {
          const result = await bridge.syncTimecode({
            angles: multicamCandidateAngles.map(() => ({
              timecode: '00:00:00:00',
              fps: project.fps,
            })),
            timelineFps: project.fps,
            referenceIndex: 0,
          })
          store.setSyncResult({
            method: result.method,
            referenceIndex: result.referenceIndex,
            offsets: [...result.offsets],
            elapsedMs: result.elapsedMs,
          })
        } else {
          store.setSyncResult({
            method,
            referenceIndex: 0,
            offsets: multicamCandidateAngles.map((a) => ({
              angleIndex: a.angleIndex,
              offsetFrames: 0,
              offsetSeconds: 0,
              confidence: 1,
            })),
            elapsedMs: 0,
          })
        }
      } catch (err) {
        store.setSyncResult(null, err instanceof Error ? err.message : String(err))
      }
    },
    [mediaById, multicamCandidateAngles, project.fps, t],
  )

  const handleCreateMulticam = useCallback((command: CreateMulticamSequenceCommand) => {
    const typedCmd: EditorCommand = {
      op: 'createMulticamSequence',
      sequence_id: command.sequenceId,
      item_id: command.itemId,
      track_id: command.trackId,
      name: command.name,
      from: command.from,
      duration_in_frames: command.durationInFrames,
      angles: command.angles.map((a) => ({
        angleIndex: a.angleIndex,
        label: a.label,
        mediaId: a.mediaId,
        sourceStartFrames: a.sourceStartFrames,
        syncOffsetFrames: a.syncOffsetFrames,
        audioEnabled: a.audioEnabled,
      })),
      audio_mode: command.audioMode,
      sync_method: command.syncMethod,
      active_angle: command.activeAngle,
    }
    void useSessionStore
      .getState()
      .dispatchCommand(typedCmd, { type: 'CREATE_MULTICAM_SEQUENCE' })
    const store = useMulticamStore.getState()
    store.openMonitor(command.itemId, {
      id: command.sequenceId,
      name: command.name,
      angles: command.angles.map((a) => ({
        angleIndex: a.angleIndex,
        label: a.label,
        mediaId: a.mediaId,
        sourceStartFrames: a.sourceStartFrames,
        syncOffsetFrames: a.syncOffsetFrames,
        audioEnabled: a.audioEnabled,
      })),
      activeAngle: command.activeAngle,
      cuts: [],
      audioMode: command.audioMode,
      syncMethod: command.syncMethod,
    })
    store.closeSyncDialog()
  }, [])

  const firstVideoTrackId = tracks.find((tr) => tr.kind !== 'audio')?.id ?? tracks[0]?.id ?? 'track-1'
  const multicamDuration = Math.max(
    project.fps * 5,
    ...items.filter((i) => i.type === 'video').map((i) => i.durationInFrames),
  )
  const multicamItemId = useMemo(
    () => `mc-item-${project.id}-${Date.now().toString(36)}`,
    // Regenerate a fresh item id each time the sync dialog opens or the project changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [multicamSyncOpen, project.id],
  )

  useEffect(() => {
    if (!ofxManagerOpen && !wasmCandidate && !aeReport) return
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      if (aeReport) {
        onCloseAeReport()
      } else if (wasmCandidate) {
        onCloseWasmCandidate()
      } else if (ofxManagerOpen) {
        onCloseOfxManager()
      }
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [
    aeReport,
    ofxManagerOpen,
    onCloseAeReport,
    onCloseOfxManager,
    onCloseWasmCandidate,
    wasmCandidate,
  ])

  return (
    <>
      {interchangeMode !== null && (
        <Suspense fallback={null}>
          <LazyTimelineInterchangeDialog
            open
            initialMode={interchangeMode}
            defaultSequenceName={project.name}
            defaultFps={project.fps}
            defaultWidth={project.width}
            defaultHeight={project.height}
            onClose={onCloseInterchange}
            onExport={handleInterchangeExport}
            onImport={handleInterchangeImport}
          />
        </Suspense>
      )}

      {ofxManagerOpen && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm">
          <OfxPluginManagerDialog
            open
            scanning={ofxScanning}
            customDirectories={ofxDirectories}
            disabledPluginIds={ofxDisabledIds}
            report={ofxReport}
            onAddDirectory={(dir) =>
              setOfxDirectories((prev) => (prev.includes(dir) ? prev : [...prev, dir]))
            }
            onRemoveDirectory={(dir) =>
              setOfxDirectories((prev) => prev.filter((item) => item !== dir))
            }
            onTogglePluginEnabled={(pluginId, enabled) =>
              setOfxDisabledIds((prev) => {
                const next = new Set(prev)
                if (enabled) next.delete(pluginId)
                else next.add(pluginId)
                return next
              })
            }
            onScanNow={() => {
              void handleScanOfx()
            }}
            onAddEffect={handleAddOfxEffect}
            onClose={onCloseOfxManager}
          />
        </div>
      )}

      {wasmCandidate && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm">
          <WasmPluginInstallDialog
            open
            plugin={wasmCandidate.plugin}
            installing={wasmInstalling}
            errorMessage={wasmError}
            onInstall={(plugin) => {
              void handleInstallWasm(plugin)
            }}
            onCancel={onCloseWasmCandidate}
          />
        </div>
      )}

      {aeReport && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm">
          <AeImportSummaryDialog
            open
            report={aeReport}
            onConfirm={onCloseAeReport}
            onClose={onCloseAeReport}
          />
        </div>
      )}

      <MulticamSyncDialog
        open={multicamSyncOpen}
        sequenceId={`mc-seq-${project.id}`}
        itemId={multicamItemId}
        trackId={firstVideoTrackId}
        from={0}
        durationInFrames={multicamDuration}
        angles={multicamCandidateAngles}
        syncMethod={multicamSyncMethod}
        syncResult={multicamSyncResult}
        isSyncing={multicamIsSyncing}
        syncError={multicamSyncError}
        onSyncMethodChange={(m) => useMulticamStore.getState().setSyncMethod(m)}
        onRunSync={handleRunMulticamSync}
        onCreate={handleCreateMulticam}
        onClose={() => useMulticamStore.getState().closeSyncDialog()}
      />
    </>
  )
})

export { mapAeReport, mapWasmDescriptor }
