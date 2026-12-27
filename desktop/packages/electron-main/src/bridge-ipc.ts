import type { HandlerDetails, IpcMain, WindowOpenHandlerResponse } from 'electron'
import { randomUUID } from 'node:crypto'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import type {
  AudioPluginProbeOptions,
  AudioPluginScanOptions,
  CameraViewOptions,
  ComputeGroundPlaneRequest,
  InterchangeOptionsInfo,
  MulticamViewSpec,
  NativeRenderQueueJobSpec,
  OfxScanOptions,
  PdcStripInput,
  SolveCameraTrackRequest,
  SyncMulticamAudioRequest,
  SyncMulticamTimecodeRequest,
  TrackMaskRequest,
  TrackPlanarRequest,
  TrackPointRequest,
  WasmValidateOptions,
  WriteBinaryFileResult,
} from '@editor/host-bridge'
import {
  AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL,
  AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL,
  AUDIO_PLUGINS_PROBE_CHANNEL,
  AUDIO_PLUGINS_SCAN_CHANNEL,
  COLOR_COMPUTE_SHOT_MATCH_CHANNEL,
  FILES_WRITE_BINARY_CHANNEL,
  INTERCHANGE_EXPORT_CHANNEL,
  INTERCHANGE_EXPORT_FILE_CHANNEL,
  INTERCHANGE_IMPORT_CHANNEL,
  INTERCHANGE_IMPORT_FILE_CHANNEL,
  MULTICAM_GRID_HIT_TEST_CHANNEL,
  MULTICAM_SYNC_AUDIO_CHANNEL,
  MULTICAM_SYNC_TIMECODE_CHANNEL,
  PLAYBACK_SET_CAMERA_VIEW_CHANNEL,
  PLAYBACK_SET_MULTICAM_VIEW_CHANNEL,
  PLUGINS_GET_OFX_PARAMS_CHANNEL,
  PLUGINS_IMPORT_AE_BRIDGE_JSON_CHANNEL,
  PLUGINS_LIST_OFX_CHANNEL,
  PLUGINS_LIST_WASM_CHANNEL,
  PLUGINS_OFX_CRASH_EVENTS_CHANNEL,
  PLUGINS_RELOAD_OFX_CHANNEL,
  PLUGINS_SCAN_OFX_CHANNEL,
  PLUGINS_VALIDATE_WASM_CHANNEL,
  RENDER_QUEUE_CANCEL_CHANNEL,
  RENDER_QUEUE_CLEAR_ALL_CHANNEL,
  RENDER_QUEUE_CLEAR_COMPLETED_CHANNEL,
  RENDER_QUEUE_ENQUEUE_CHANNEL,
  RENDER_QUEUE_MOVE_JOB_CHANNEL,
  RENDER_QUEUE_REMOVE_CHANNEL,
  RENDER_QUEUE_REORDER_CHANNEL,
  RENDER_QUEUE_RETRY_CHANNEL,
  RENDER_QUEUE_SET_PAUSED_CHANNEL,
  RENDER_QUEUE_SNAPSHOT_CHANNEL,
  ROTO_CAPABILITIES_CHANNEL,
  ROTO_INSTALL_MODEL_PART_CHANNEL,
  ROTO_MODEL_STATUS_CHANNEL,
  ROTO_PROMPT_HASH_CHANNEL,
  ROTO_REMOVE_MODEL_CHANNEL,
  TRACKER_COMPUTE_GROUND_PLANE_CHANNEL,
  TRACKER_MASK_CHANNEL,
  TRACKER_PLANAR_CHANNEL,
  TRACKER_POINT_CHANNEL,
  TRACKER_SOLVE_CAMERA_CHANNEL,
} from './channels'
import type { EngineHost } from './engine-host'
import { authorize, type OperationPolicy } from './operation-policy'
import { retryOnBusy } from './workspace-fs'

function toUint8Array(raw: unknown, label: string): Uint8Array {
  if (raw instanceof Uint8Array) return raw
  if (raw instanceof ArrayBuffer) return new Uint8Array(raw)
  if (ArrayBuffer.isView(raw)) {
    return new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength)
  }
  if (Array.isArray(raw)) return new Uint8Array(raw as number[])
  throw new Error(`${label} must be a Uint8Array`)
}

const PARENT_TRAVERSAL_RE = /(^|[\\/])\.\.([\\/]|$)/

/**
 * Validates that `destPath` is a non-empty, null-byte-free, traversal-free absolute file path
 * (not a root or trailing-separator directory path) before writing binary export output.
 */
export function validateAbsoluteOutputFilePath(destPath: unknown): string {
  if (typeof destPath !== 'string') {
    throw new Error('Destination path must be a non-empty absolute file path')
  }
  if (destPath.includes('\0')) {
    throw new Error('Destination path must not contain null bytes')
  }
  const trimmed = destPath.trim()
  if (trimmed.length === 0) {
    throw new Error('Destination path must not be empty')
  }
  if (PARENT_TRAVERSAL_RE.test(trimmed)) {
    throw new Error(`Destination path must not contain parent traversal segments: ${trimmed}`)
  }
  if (trimmed.endsWith('/') || trimmed.endsWith('\\')) {
    throw new Error(`Destination path must point to a file, not a directory: ${trimmed}`)
  }
  if (!path.isAbsolute(trimmed)) {
    throw new Error(`Destination path must be absolute: ${trimmed}`)
  }
  const normalized = path.normalize(trimmed)
  const parsed = path.parse(normalized)
  if (parsed.base.length === 0 || normalized === parsed.root) {
    throw new Error(`Destination path must point to a file, not a directory: ${trimmed}`)
  }
  return normalized
}

export async function writeBinaryFileAtomic(
  destPath: unknown,
  rawData: unknown,
): Promise<WriteBinaryFileResult> {
  const resolved = validateAbsoluteOutputFilePath(destPath)
  const bytes = toUint8Array(rawData, 'data')
  await fs.mkdir(path.dirname(resolved), { recursive: true })
  const tmpPath = `${resolved}.${process.pid}.${randomUUID()}.tmp`
  try {
    await fs.writeFile(tmpPath, bytes)
    await retryOnBusy(() => fs.rename(tmpPath, resolved))
    return { ok: true, bytesWritten: bytes.byteLength }
  } catch (err) {
    await fs.unlink(tmpPath).catch(() => {})
    throw err
  }
}

async function pausePersistedRenderQueueFile(storePath: string): Promise<boolean> {
  let raw: string
  try {
    raw = await fs.readFile(storePath, 'utf8')
  } catch {
    return false
  }
  let parsed: Record<string, unknown>
  try {
    const data = JSON.parse(raw)
    if (!data || typeof data !== 'object' || Array.isArray(data)) return false
    parsed = data as Record<string, unknown>
  } catch {
    return false
  }
  if (parsed.paused === true) return true
  const updated = JSON.stringify({ ...parsed, paused: true }, null, 2)
  await writeBinaryFileAtomic(storePath, new TextEncoder().encode(updated))
  return true
}

export function registerExtendedBridgeIpc(options: {
  readonly ipcMain: Pick<IpcMain, 'handle'>
  readonly getHost: () => EngineHost | null
  readonly modelsRoot: string
  readonly policy?: OperationPolicy
  readonly renderQueueStorePath?: string
}): void {
  const { ipcMain, getHost, modelsRoot, renderQueueStorePath } = options
  const policy = options.policy ?? {}
  const requireHost = (): EngineHost => {
    const h = getHost()
    if (!h) throw new Error('EngineHost is not initialized')
    return h
  }

  let queuePolicyCheck: Promise<void> | null = null
  const enforceRenderQueuePolicy = async (pauseOpenQueue: boolean): Promise<void> => {
    if (!policy.authorizeOperation) return
    const run = async () => {
      const decision = await policy.authorizeOperation!('export').catch(() => ({ allowed: false }))
      if (decision.allowed === true) return
      let hadPersistedFile = false
      if (renderQueueStorePath) {
        hadPersistedFile = await pausePersistedRenderQueueFile(renderQueueStorePath).catch(() => false)
      }
      const activeHost = getHost()
      if (activeHost && (pauseOpenQueue || hadPersistedFile)) {
        await activeHost.renderQueueSetPaused(true).catch(() => {})
      }
    }
    const next = (queuePolicyCheck ?? Promise.resolve()).then(run, run)
    queuePolicyCheck = next
    await next
  }

  // On startup, pause any persisted queue before the worker opens it if export is denied.
  if (policy.authorizeOperation) {
    void enforceRenderQueuePolicy(!renderQueueStorePath)
  }

  // Direct atomic binary file write (e.g. desktop Smart Copy export)
  ipcMain.handle(FILES_WRITE_BINARY_CHANNEL, async (_e, destPath: string, data: unknown) => {
    await authorize(policy, 'export')
    return writeBinaryFileAtomic(destPath, data)
  })

  // Live 3D camera view preset/orbit & GPU multicam grid controls
  ipcMain.handle(
    PLAYBACK_SET_CAMERA_VIEW_CHANNEL,
    (_e, cameraOptions: CameraViewOptions | null) =>
      requireHost().setCameraView(cameraOptions ?? null),
  )
  ipcMain.handle(PLAYBACK_SET_MULTICAM_VIEW_CHANNEL, (_e, spec: MulticamViewSpec | null) =>
    requireHost().setMulticamView(spec ?? null),
  )

  // Native persistent Render Queue
  ipcMain.handle(RENDER_QUEUE_SNAPSHOT_CHANNEL, async () => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueSnapshot()
  })
  ipcMain.handle(RENDER_QUEUE_ENQUEUE_CHANNEL, async (_e, spec: NativeRenderQueueJobSpec) => {
    await authorize(policy, 'export')
    const normalized: NativeRenderQueueJobSpec = {
      ...spec,
      outPath: path.resolve(spec.outPath),
      ...(spec.sidecarSrtPath ? { sidecarSrtPath: path.resolve(spec.sidecarSrtPath) } : {}),
    }
    return requireHost().renderQueueEnqueue(normalized)
  })
  ipcMain.handle(RENDER_QUEUE_REMOVE_CHANNEL, async (_e, jobId: string) => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueRemove(String(jobId ?? ''))
  })
  ipcMain.handle(RENDER_QUEUE_REORDER_CHANNEL, async (_e, jobId: string, newIndex: number) => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueReorder(String(jobId ?? ''), Number(newIndex ?? 0))
  })
  ipcMain.handle(RENDER_QUEUE_MOVE_JOB_CHANNEL, async (_e, jobId: string, delta: number) => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueMoveJob(String(jobId ?? ''), Number(delta ?? 0))
  })
  ipcMain.handle(RENDER_QUEUE_SET_PAUSED_CHANNEL, async (_e, paused: boolean) => {
    const nextPaused = Boolean(paused)
    if (!nextPaused) await authorize(policy, 'export')
    return requireHost().renderQueueSetPaused(nextPaused)
  })
  ipcMain.handle(RENDER_QUEUE_CANCEL_CHANNEL, async (_e, jobId: string) => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueCancel(String(jobId ?? ''))
  })
  ipcMain.handle(RENDER_QUEUE_RETRY_CHANNEL, async (_e, jobId: string) => {
    await authorize(policy, 'export')
    return requireHost().renderQueueRetry(String(jobId ?? ''))
  })
  ipcMain.handle(RENDER_QUEUE_CLEAR_COMPLETED_CHANNEL, async () => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueClearCompleted()
  })
  ipcMain.handle(RENDER_QUEUE_CLEAR_ALL_CHANNEL, async () => {
    await enforceRenderQueuePolicy(true)
    return requireHost().renderQueueClearAll()
  })

  // Native Shot Color Match
  ipcMain.handle(COLOR_COMPUTE_SHOT_MATCH_CHANNEL, (_e, sourceRgba: unknown, referenceRgba: unknown) =>
    requireHost().computeShotColorMatch(
      toUint8Array(sourceRgba, 'sourceRgba'),
      toUint8Array(referenceRgba, 'referenceRgba'),
    ),
  )

  // Audio Plugins (CLAP / VST3 / AU)
  ipcMain.handle(AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL, () =>
    requireHost().audioPluginDefaultSearchPaths(),
  )
  ipcMain.handle(AUDIO_PLUGINS_SCAN_CHANNEL, (_e, scanOptions?: AudioPluginScanOptions) =>
    requireHost().scanAudioPlugins(scanOptions),
  )
  ipcMain.handle(
    AUDIO_PLUGINS_PROBE_CHANNEL,
    (_e, pluginPath: string, probeOptions?: AudioPluginProbeOptions) =>
      requireHost().probeAudioPlugin(path.resolve(String(pluginPath ?? '')), probeOptions),
  )
  ipcMain.handle(AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL, (_e, strips: readonly PdcStripInput[]) =>
    requireHost().computeAudioPdc(Array.isArray(strips) ? strips : []),
  )

  // OpenFX 1.5, Sandboxed Wasmtime Plugins & AE Bridge Import
  ipcMain.handle(PLUGINS_SCAN_OFX_CHANNEL, (_e, scanOptions?: OfxScanOptions) =>
    requireHost().scanOfxPlugins(scanOptions),
  )
  ipcMain.handle(PLUGINS_LIST_OFX_CHANNEL, () => requireHost().listOfxPlugins())
  ipcMain.handle(PLUGINS_GET_OFX_PARAMS_CHANNEL, (_e, pluginId: string, bundlePath?: string) =>
    requireHost().getOfxPluginParams(
      String(pluginId ?? ''),
      typeof bundlePath === 'string' && bundlePath.length > 0 ? path.resolve(bundlePath) : undefined,
    ),
  )
  ipcMain.handle(PLUGINS_RELOAD_OFX_CHANNEL, (_e, instanceId: string) =>
    requireHost().reloadOfxPlugin(String(instanceId ?? '')),
  )
  ipcMain.handle(PLUGINS_OFX_CRASH_EVENTS_CHANNEL, (_e, drain?: boolean) =>
    requireHost().ofxCrashEvents(typeof drain === 'boolean' ? drain : undefined),
  )
  ipcMain.handle(
    PLUGINS_VALIDATE_WASM_CHANNEL,
    (_e, wasmPath: string, validateOptions?: WasmValidateOptions) =>
      requireHost().validateWasmPlugin(path.resolve(String(wasmPath ?? '')), validateOptions),
  )
  ipcMain.handle(PLUGINS_LIST_WASM_CHANNEL, () => requireHost().listWasmPlugins())
  ipcMain.handle(
    PLUGINS_IMPORT_AE_BRIDGE_JSON_CHANNEL,
    (_e, aeBridgeJson: string, projectNameOverride?: string) =>
      requireHost().importAeBridgeJson(
        String(aeBridgeJson ?? ''),
        typeof projectNameOverride === 'string' ? projectNameOverride : undefined,
      ),
  )

  // Editorial Interchange (OTIO / FCPXML / EDL / AAF)
  ipcMain.handle(
    INTERCHANGE_EXPORT_CHANNEL,
    async (_e, projectJson: string, format: string, opts?: InterchangeOptionsInfo) => {
      await authorize(policy, 'export')
      return requireHost().interchangeExport(String(projectJson ?? ''), String(format ?? ''), opts)
    },
  )
  ipcMain.handle(
    INTERCHANGE_IMPORT_CHANNEL,
    (_e, bytes: unknown, format: string, opts?: InterchangeOptionsInfo) =>
      requireHost().interchangeImport(toUint8Array(bytes, 'bytes'), String(format ?? ''), opts),
  )
  ipcMain.handle(
    INTERCHANGE_EXPORT_FILE_CHANNEL,
    async (_e, projectJson: string, outPath: string, format?: string, opts?: InterchangeOptionsInfo) => {
      await authorize(policy, 'export')
      return requireHost().interchangeExportFile(
        String(projectJson ?? ''),
        path.resolve(String(outPath ?? '')),
        typeof format === 'string' ? format : undefined,
        opts,
      )
    },
  )
  ipcMain.handle(
    INTERCHANGE_IMPORT_FILE_CHANNEL,
    (_e, inPath: string, format?: string, opts?: InterchangeOptionsInfo) =>
      requireHost().interchangeImportFile(
        path.resolve(String(inPath ?? '')),
        typeof format === 'string' ? format : undefined,
        opts,
      ),
  )

  // Multicam Sync & Grid Hit-Test
  ipcMain.handle(MULTICAM_SYNC_AUDIO_CHANNEL, (_e, req: SyncMulticamAudioRequest) =>
    requireHost().syncMulticamAudio({
      ...req,
      mediaPaths: Array.isArray(req.mediaPaths) ? req.mediaPaths.map((p) => path.resolve(String(p))) : [],
    }),
  )
  ipcMain.handle(MULTICAM_SYNC_TIMECODE_CHANNEL, (_e, req: SyncMulticamTimecodeRequest) =>
    requireHost().syncMulticamTimecode(req),
  )
  ipcMain.handle(MULTICAM_GRID_HIT_TEST_CHANNEL, (_e, layout: string, nx: number, ny: number) =>
    requireHost().multicamGridHitTest(String(layout ?? ''), Number(nx ?? 0), Number(ny ?? 0)),
  )

  // 2D & 3D Trackers
  ipcMain.handle(TRACKER_POINT_CHANNEL, (_e, req: TrackPointRequest) =>
    requireHost().trackPoint({ ...req, mediaPath: path.resolve(String(req.mediaPath ?? '')) }),
  )
  ipcMain.handle(TRACKER_PLANAR_CHANNEL, (_e, req: TrackPlanarRequest) =>
    requireHost().trackPlanar({ ...req, mediaPath: path.resolve(String(req.mediaPath ?? '')) }),
  )
  ipcMain.handle(TRACKER_MASK_CHANNEL, (_e, req: TrackMaskRequest) =>
    requireHost().trackMask({ ...req, mediaPath: path.resolve(String(req.mediaPath ?? '')) }),
  )
  ipcMain.handle(TRACKER_SOLVE_CAMERA_CHANNEL, (_e, req: SolveCameraTrackRequest) =>
    requireHost().solveCameraTrack({ ...req, mediaPath: path.resolve(String(req.mediaPath ?? '')) }),
  )
  ipcMain.handle(TRACKER_COMPUTE_GROUND_PLANE_CHANNEL, (_e, req: ComputeGroundPlaneRequest) =>
    requireHost().computeGroundPlane(req),
  )

  // Roto (SAM 2.1 ONNX Model Store) & Capabilities
  ipcMain.handle(ROTO_MODEL_STATUS_CHANNEL, () => requireHost().rotoModelStatus(modelsRoot))
  ipcMain.handle(ROTO_INSTALL_MODEL_PART_CHANNEL, (_e, fileName: string) =>
    requireHost().rotoInstallModelPart(modelsRoot, String(fileName ?? '')),
  )
  ipcMain.handle(ROTO_REMOVE_MODEL_CHANNEL, () => requireHost().rotoRemoveModel(modelsRoot))
  ipcMain.handle(ROTO_PROMPT_HASH_CHANNEL, (_e, promptsJson: string) =>
    requireHost().rotoPromptHash(String(promptsJson ?? '')),
  )
  ipcMain.handle(ROTO_CAPABILITIES_CHANNEL, () => requireHost().rotoCapabilities())
}

/**
 * Window open policy for the main desktop BrowserWindow (UX-04):
 * - External `https://` URLs open in the OS browser via `shell.openExternal` and return `{ action: 'deny' }`.
 * - Blank popout windows (`about:blank` / empty URL) for `WindowPortal` (e.g. detached Audio EQ) are allowed
 *   with hardened `webPreferences` so opener DOM portals keep working cleanly.
 * - Same-origin `${appScheme}://app/...` URLs (e.g. `<a href="/docs" target="_blank">`) open in a clean
 *   secondary app window with the same preload and security flags.
 * - Every other protocol (`http:`, `file:`, `javascript:`, `data:`, malformed URLs) is strictly denied.
 */
export function createWindowOpenHandler(options: {
  readonly appScheme: string
  readonly preloadPath: string
  readonly openExternal: (url: string) => Promise<void>
  readonly onExternalError?: (url: string, error: unknown) => void
}): (details: Pick<HandlerDetails, 'url'>) => WindowOpenHandlerResponse {
  const expectedProtocol = `${options.appScheme.toLowerCase()}:`
  return (details) => {
    const rawUrl = typeof details.url === 'string' ? details.url.trim() : ''
    if (rawUrl === '' || rawUrl === 'about:blank') {
      return {
        action: 'allow',
        overrideBrowserWindowOptions: {
          autoHideMenuBar: true,
          backgroundColor: '#111111',
          webPreferences: {
            contextIsolation: true,
            nodeIntegration: false,
          },
        },
      }
    }

    let parsed: URL
    try {
      parsed = new URL(rawUrl)
    } catch {
      return { action: 'deny' }
    }

    if (parsed.protocol === 'https:') {
      const safeUrl = parsed.toString()
      void Promise.resolve(options.openExternal(safeUrl)).catch((error: unknown) => {
        options.onExternalError?.(safeUrl, error)
      })
      return { action: 'deny' }
    }

    if (parsed.protocol.toLowerCase() === expectedProtocol && parsed.hostname.toLowerCase() === 'app') {
      return {
        action: 'allow',
        overrideBrowserWindowOptions: {
          autoHideMenuBar: true,
          backgroundColor: '#111111',
          webPreferences: {
            preload: options.preloadPath,
            contextIsolation: true,
            nodeIntegration: false,
          },
        },
      }
    }

    return { action: 'deny' }
  }
}
