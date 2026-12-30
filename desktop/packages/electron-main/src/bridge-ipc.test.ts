import { EventEmitter } from 'node:events'
import { existsSync, readFileSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it, vi } from 'vitest'
import { useTempDirTracker } from '../test/test-helpers'
import {
  EDITOR_COMMAND_OPS,
  type AudioStripTelemetry,
  type CameraViewOptions,
  type EditorCommand,
  type ExportJobRequest,
  type MulticamViewSpec,
} from '@editor/host-bridge'
import {
  createWindowOpenHandler,
  registerExtendedBridgeIpc,
  validateAbsoluteOutputFilePath,
  writeBinaryFileAtomic,
} from './bridge-ipc'
import { registerDocumentIpc } from './document-ipc'
import { registerMediaIpc, registerWorkspaceIpc } from './workspace-ipc'
import {
  AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL,
  AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL,
  AUDIO_PLUGINS_PROBE_CHANNEL,
  AUDIO_PLUGINS_SCAN_CHANNEL,
  COLOR_COMPUTE_SHOT_MATCH_CHANNEL,
  DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL,
  DOCUMENT_PATCH_CHANNEL,
  DOCUMENT_PREVIEW_COMMAND_CHANNEL,
  DOCUMENT_SNAPSHOT_CHANNEL,
  EXPORT_START_CHANNEL,
  FILES_STAT_PATHS_CHANNEL,
  FILES_WRITE_BINARY_CHANNEL,
  INTERCHANGE_EXPORT_CHANNEL,
  INTERCHANGE_EXPORT_FILE_CHANNEL,
  INTERCHANGE_IMPORT_CHANNEL,
  INTERCHANGE_IMPORT_FILE_CHANNEL,
  MEDIA_PROBE_CHANNEL,
  MEDIA_PROXY_GENERATE_CHANNEL,
  MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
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
  WORKSPACE_ENSURE_DIR_CHANNEL,
  WORKSPACE_LIST_CHANNEL,
  WORKSPACE_READ_BYTES_CHANNEL,
  WORKSPACE_READ_TEXT_CHANNEL,
  WORKSPACE_REMOVE_CHANNEL,
  WORKSPACE_RESOLVE_PATH_CHANNEL,
  WORKSPACE_STAT_CHANNEL,
  WORKSPACE_WRITE_BYTES_CHANNEL,
  WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL,
  WORKSPACE_WRITE_TEXT_CHANNEL,
} from './channels'

const here = path.dirname(fileURLToPath(import.meta.url))
const rustCommandsCatalogPath = path.resolve(
  here,
  '../../../../crates/editor-core/src/commands/catalog.rs',
)

describe('HostBridge EditorCommand parity (ARCH-06 / ARCH-05 / UX-13 / ARCH-09)', () => {
  it('covers 100% of Rust COMMAND_CATALOG ops plus setEffectEnabled', () => {
    const source = readFileSync(rustCommandsCatalogPath, 'utf8')
    const catalogBlock = /pub const COMMAND_CATALOG: &\[CommandMeta\] = &\[([\s\S]*?)\n\];/.exec(source)
    expect(catalogBlock).not.toBeNull()
    const rustOps = [...catalogBlock![1]!.matchAll(/name:\s*"([^"]+)"/g)].map((m) => m[1]!)
    expect(rustOps.length).toBeGreaterThanOrEqual(88)

    const tsOps = new Set<string>(EDITOR_COMMAND_OPS)
    const missingInTs = rustOps.filter((op) => !tsOps.has(op))
    expect(missingInTs).toEqual([])
    expect(tsOps.has('setEffectEnabled')).toBe(true)
    expect(tsOps.size).toBe(EDITOR_COMMAND_OPS.length)
  })

  it('type-checks newly added EditorCommand variants, ExportJobRequest.alphaMode, and AudioStripTelemetry.gainReductionDb', () => {
    const typedCommands: readonly EditorCommand[] = [
      {
        op: 'addEffect',
        item_id: 'clip-1',
        effect_id: 'fx-ofx-1',
        kind: 'ofx:com.example.glow',
        params: {
          intensity: 0.75,
          preserveAlpha: true,
          bundlePath: '/Library/OFX/Plugins/Glow.ofx.bundle',
        },
      },
      { op: 'setEffectEnabled', item_id: 'clip-1', effect_id: 'fx-1', enabled: false },
      { op: 'updateEffectParam', item_id: 'clip-1', effect_id: 'fx-1', param: 'gain', value: 1.5 },
      { op: 'updateEffectParam', item_id: 'clip-1', effect_id: 'fx-1', param: 'enabled', value: true },
      { op: 'updateEffectParam', item_id: 'clip-1', effect_id: 'fx-1', param: 'spec', value: '{"pins":[]}' },
      { op: 'setStripDsp', strip_id: 'track-a1', dsp: { bypass: false } },
      { op: 'updateStripDsp', strip_id: 'track-a1', patch: { bypass: true } },
      { op: 'bypassStripDsp', strip_id: 'track-a1', bypass: true, processor: 'compressor' },
      { op: 'reorderStripDsp', strip_id: 'track-a1', order: ['parametricEq', 'compressor'] },
      { op: 'normalizeStripLoudness', strip_id: 'track-a1', target_lufs: -14, measured_lufs: -18 },
      {
        op: 'addAudioPlugin',
        strip_id: 'track-a1',
        slot: { id: 'slot-1', pluginId: 'com.demo.eq', name: 'Demo EQ', format: 'clap' },
      },
      { op: 'removeAudioPlugin', strip_id: 'track-a1', slot_id: 'slot-1' },
      { op: 'bypassAudioPlugin', strip_id: 'track-a1', slot_id: 'slot-1', bypassed: true },
      { op: 'setAudioPluginParam', strip_id: 'track-a1', slot_id: 'slot-1', param_id: 1, value: 0.5 },
      { op: 'reorderAudioPlugins', strip_id: 'track-a1', order: ['slot-1'] },
      {
        op: 'applyPointTrack',
        item_id: 'clip-1',
        target: { kind: 'transform', applyPosition: true },
        track: { source: 'single', referenceFrame: 0, referencePosition: [100, 100], samples: [] },
      },
      {
        op: 'applyPlanarTrack',
        item_id: 'clip-1',
        curve: {
          referenceFrame: 0,
          referenceQuad: [
            [0, 0],
            [100, 0],
            [100, 100],
            [0, 100],
          ],
          samples: [],
        },
      },
      {
        op: 'applyMaskTrack',
        item_id: 'mask-1',
        curve: { referenceFrame: 0, width: 1920, height: 1080, samples: [] },
      },
      { op: 'addTextAnimator', item_id: 'text-1', animator_id: 'anim-1', name: 'Fade Up' },
      { op: 'removeTextAnimator', item_id: 'text-1', animator_id: 'anim-1' },
      { op: 'setTextAnimators', item_id: 'text-1', animators: [] },
      { op: 'setTextPath', item_id: 'text-1', path: null },
      { op: 'setLayer3d', item_id: 'clip-1', is_3d: true, collapse_transformations: false },
      { op: 'setTransform3d', item_id: 'clip-1', patch: { position: [0, 0, -200] } },
      { op: 'addCamera', id: 'cam-1', duration_in_frames: 120, focal_length_mm: 50 },
      { op: 'updateCamera', camera_id: 'cam-1', patch: { focalLengthMm: 35 } },
      { op: 'addNull3d', id: 'null-1', track_id: 'track-1', duration_in_frames: 120 },
      { op: 'addLight3d', id: 'light-1', duration_in_frames: 120, kind: 'spot' },
      { op: 'updateLight3d', light_id: 'light-1', patch: { intensity: 1.25 } },
      { op: 'removeLight3d', light_id: 'light-1' },
      { op: 'setExtrusion', item_id: 'text-1', extrusion: { depth: 24, bevelStyle: 'convex' } },
      { op: 'addGltfModel', id: 'model-1', track_id: 'track-1', duration_in_frames: 120, media_id: 'm1' },
      {
        op: 'applyCameraSolve',
        camera_id: 'cam-solve',
        duration_in_frames: 120,
        focal_length_mm: 35,
        keyframes: [{ frame: 0, position: [0, 0, 0], orientation: [0, 0, 0] }],
      },
      {
        op: 'createMulticamSequence',
        sequence_id: 'mc-1',
        item_id: 'mc-item-1',
        track_id: 'track-1',
        from: 0,
        duration_in_frames: 300,
        angles: [{ angleIndex: 0, label: 'Cam A', mediaId: 'm1' }],
      },
      { op: 'switchMulticamAngle', item_id: 'mc-item-1', timeline_frame: 30, angle_index: 1 },
      { op: 'flattenMulticam', item_id: 'mc-item-1' },
    ]
    expect(typedCommands.length).toBe(36)

    const exportReq: ExportJobRequest = {
      projectJson: '{}',
      mediaFiles: {},
      outPath: '/tmp/out.mov',
      codec: 'prores_4444',
      audioCodec: 'pcm_s16le',
      alphaMode: 'straight',
    }
    expect(exportReq.alphaMode).toBe('straight')

    const stripTelemetry: AudioStripTelemetry = {
      id: 'track-a1',
      peakL: 0.5,
      peakR: 0.5,
      rmsL: 0.25,
      rmsR: 0.25,
      volumeDb: 0,
      pan: 0,
      gainReductionDb: 3.2,
    }
    expect(stripTelemetry.gainReductionDb).toBe(3.2)
  })
})

describe('registerExtendedBridgeIpc (ARCH-02 / UX-03 / ARCH-08)', () => {
  it('routes every new N-API IPC channel to EngineHost with normalized paths and modelsRoot', async () => {
    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const hostMock = {
      setCameraView: vi.fn(async () => undefined),
      setMulticamView: vi.fn(async () => undefined),
      renderQueueSnapshot: vi.fn(async () => ({ version: 1, paused: false, jobs: [] })),
      renderQueueEnqueue: vi.fn(async (spec) => ({ id: 'job-1', ...spec })),
      renderQueueRemove: vi.fn(async () => true),
      renderQueueReorder: vi.fn(async () => true),
      renderQueueMoveJob: vi.fn(async () => true),
      renderQueueSetPaused: vi.fn(async () => undefined),
      renderQueueCancel: vi.fn(async () => true),
      renderQueueRetry: vi.fn(async () => true),
      renderQueueClearCompleted: vi.fn(async () => 2),
      renderQueueClearAll: vi.fn(async () => 3),
      computeShotColorMatch: vi.fn(async () => ({ sampleCount: 1 })),
      audioPluginDefaultSearchPaths: vi.fn(async () => ['/Library/Audio/Plug-Ins/CLAP']),
      scanAudioPlugins: vi.fn(async () => ({ plugins: [], scannedPaths: [], failedPaths: [], elapsedMs: 1 })),
      probeAudioPlugin: vi.fn(async () => []),
      computeAudioPdc: vi.fn(async () => ({ strips: [], masterLatencySamples: 0 })),
      scanOfxPlugins: vi.fn(async () => ({ plugins: [], scannedPaths: [], failedPaths: [], elapsedMs: 1 })),
      listOfxPlugins: vi.fn(async () => []),
      getOfxPluginParams: vi.fn(async () => []),
      reloadOfxPlugin: vi.fn(async (id: string) => ({ instanceId: id, reloaded: true })),
      ofxCrashEvents: vi.fn(async () => []),
      validateWasmPlugin: vi.fn(async () => ({ id: 'wasm-1' })),
      listWasmPlugins: vi.fn(async () => []),
      importAeBridgeJson: vi.fn(async () => ({ projectJson: '{}', report: {} })),
      interchangeExport: vi.fn(async () => ({ format: 'otio', bytes: new Uint8Array([1]), warnings: [] })),
      interchangeImport: vi.fn(async () => ({ format: 'otio', name: 'x', projectJson: '{}', warnings: [] })),
      interchangeExportFile: vi.fn(async () => []),
      interchangeImportFile: vi.fn(async () => ({ format: 'fcpxml', name: 'x', projectJson: '{}', warnings: [] })),
      syncMulticamAudio: vi.fn(async () => ({ method: 'audio', referenceIndex: 0, offsets: [], elapsedMs: 1 })),
      syncMulticamTimecode: vi.fn(async () => ({ method: 'timecode', referenceIndex: 0, offsets: [], elapsedMs: 1 })),
      multicamGridHitTest: vi.fn(async () => 2),
      trackPoint: vi.fn(async () => ({ referenceFrame: 0, referencePosition: [0, 0], samples: [] })),
      trackPlanar: vi.fn(async () => ({ referenceFrame: 0, referenceQuad: [[0, 0], [1, 0], [1, 1], [0, 1]], samples: [] })),
      trackMask: vi.fn(async () => ({ referenceFrame: 0, width: 100, height: 100, samples: [] })),
      solveCameraTrack: vi.fn(async () => ({ width: 100, height: 100, poses: [], points3d: [] })),
      computeGroundPlane: vi.fn(async () => ({ worldScale: 1 })),
      rotoModelStatus: vi.fn(async () => ({ id: 'sam2', installed: false })),
      rotoInstallModelPart: vi.fn(async () => undefined),
      rotoRemoveModel: vi.fn(async () => true),
      rotoPromptHash: vi.fn(async () => '0123456789abcdef'),
      rotoCapabilities: vi.fn(async () => ({ defaultModelId: 'sam2', inpaintProviderRemote: false })),
    }

    registerExtendedBridgeIpc({
      ipcMain: {
        handle: (channel: string, listener: (...args: unknown[]) => unknown) => {
          handlers.set(channel, listener)
        },
      } as never,
      getHost: () => hostMock as never,
      modelsRoot: '/safe/user-data/models',
    })

    const expectedChannels = [
      FILES_WRITE_BINARY_CHANNEL,
      PLAYBACK_SET_CAMERA_VIEW_CHANNEL,
      PLAYBACK_SET_MULTICAM_VIEW_CHANNEL,
      RENDER_QUEUE_SNAPSHOT_CHANNEL,
      RENDER_QUEUE_ENQUEUE_CHANNEL,
      RENDER_QUEUE_REMOVE_CHANNEL,
      RENDER_QUEUE_REORDER_CHANNEL,
      RENDER_QUEUE_MOVE_JOB_CHANNEL,
      RENDER_QUEUE_SET_PAUSED_CHANNEL,
      RENDER_QUEUE_CANCEL_CHANNEL,
      RENDER_QUEUE_RETRY_CHANNEL,
      RENDER_QUEUE_CLEAR_COMPLETED_CHANNEL,
      RENDER_QUEUE_CLEAR_ALL_CHANNEL,
      COLOR_COMPUTE_SHOT_MATCH_CHANNEL,
      AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL,
      AUDIO_PLUGINS_SCAN_CHANNEL,
      AUDIO_PLUGINS_PROBE_CHANNEL,
      AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL,
      PLUGINS_SCAN_OFX_CHANNEL,
      PLUGINS_LIST_OFX_CHANNEL,
      PLUGINS_GET_OFX_PARAMS_CHANNEL,
      PLUGINS_RELOAD_OFX_CHANNEL,
      PLUGINS_OFX_CRASH_EVENTS_CHANNEL,
      PLUGINS_VALIDATE_WASM_CHANNEL,
      PLUGINS_LIST_WASM_CHANNEL,
      PLUGINS_IMPORT_AE_BRIDGE_JSON_CHANNEL,
      INTERCHANGE_EXPORT_CHANNEL,
      INTERCHANGE_IMPORT_CHANNEL,
      INTERCHANGE_EXPORT_FILE_CHANNEL,
      INTERCHANGE_IMPORT_FILE_CHANNEL,
      MULTICAM_SYNC_AUDIO_CHANNEL,
      MULTICAM_SYNC_TIMECODE_CHANNEL,
      MULTICAM_GRID_HIT_TEST_CHANNEL,
      TRACKER_POINT_CHANNEL,
      TRACKER_PLANAR_CHANNEL,
      TRACKER_MASK_CHANNEL,
      TRACKER_SOLVE_CAMERA_CHANNEL,
      TRACKER_COMPUTE_GROUND_PLANE_CHANNEL,
      ROTO_MODEL_STATUS_CHANNEL,
      ROTO_INSTALL_MODEL_PART_CHANNEL,
      ROTO_REMOVE_MODEL_CHANNEL,
      ROTO_PROMPT_HASH_CHANNEL,
      ROTO_CAPABILITIES_CHANNEL,
    ]
    for (const ch of expectedChannels) {
      expect(handlers.has(ch)).toBe(true)
    }

    await handlers.get(RENDER_QUEUE_ENQUEUE_CHANNEL)?.(
      {},
      {
        name: 'clip',
        projectJson: '{}',
        mediaFiles: {},
        outPath: 'out/video.mp4',
        codec: 'h264',
        audioCodec: 'aac',
        sidecarSrtPath: 'out/video.srt',
        sidecarSrtContent: '1\n00:00:00,000 --> 00:00:01,000\nHi\n',
      },
    )
    expect(hostMock.renderQueueEnqueue).toHaveBeenCalledWith(
      expect.objectContaining({
        outPath: path.resolve('out/video.mp4'),
        sidecarSrtPath: path.resolve('out/video.srt'),
        sidecarSrtContent: '1\n00:00:00,000 --> 00:00:01,000\nHi\n',
      }),
    )

    await handlers.get(COLOR_COMPUTE_SHOT_MATCH_CHANNEL)?.({}, new Uint8Array([1, 2, 3, 255]), new Uint8Array([4, 5, 6, 255]))
    expect(hostMock.computeShotColorMatch).toHaveBeenCalledTimes(1)

    await handlers.get(ROTO_MODEL_STATUS_CHANNEL)?.({})
    expect(hostMock.rotoModelStatus).toHaveBeenCalledWith('/safe/user-data/models')

    await handlers.get(ROTO_INSTALL_MODEL_PART_CHANNEL)?.({}, 'encoder.onnx')
    expect(hostMock.rotoInstallModelPart).toHaveBeenCalledWith('/safe/user-data/models', 'encoder.onnx')

    await handlers.get(ROTO_REMOVE_MODEL_CHANNEL)?.({})
    expect(hostMock.rotoRemoveModel).toHaveBeenCalledWith('/safe/user-data/models')

    expect(await handlers.get(MULTICAM_GRID_HIT_TEST_CHANNEL)?.({}, '2x2', 0.25, 0.75)).toBe(2)
    expect(await handlers.get(PLUGINS_RELOAD_OFX_CHANNEL)?.({}, 'inst-1')).toEqual({
      instanceId: 'inst-1',
      reloaded: true,
    })

    const camOpts: CameraViewOptions = {
      viewPreset: 'customView1',
      customOrbit: { yawDeg: -35, pitchDeg: 25, distance: 1600, target: [0, 0, 0] },
      showCameraWireframe: true,
    }
    await handlers.get(PLAYBACK_SET_CAMERA_VIEW_CHANNEL)?.({}, camOpts)
    expect(hostMock.setCameraView).toHaveBeenCalledWith(camOpts)
    await handlers.get(PLAYBACK_SET_CAMERA_VIEW_CHANNEL)?.({}, null)
    expect(hostMock.setCameraView).toHaveBeenLastCalledWith(null)

    const multicamSpec: MulticamViewSpec = { layout: '2x2', enabled: true }
    await handlers.get(PLAYBACK_SET_MULTICAM_VIEW_CHANNEL)?.({}, multicamSpec)
    expect(hostMock.setMulticamView).toHaveBeenCalledWith(multicamSpec)
    await handlers.get(PLAYBACK_SET_MULTICAM_VIEW_CHANNEL)?.({}, null)
    expect(hostMock.setMulticamView).toHaveBeenLastCalledWith(null)
  })
})

describe('createWindowOpenHandler (UX-04)', () => {
  it('opens safe https URLs externally, allows controlled WindowPortal and same-origin popouts, and denies unsafe protocols', () => {
    const opened: string[] = []
    const handler = createWindowOpenHandler({
      appScheme: 'editor',
      preloadPath: '/app/preload.cjs',
      openExternal: async (url) => {
        opened.push(url)
      },
    })

    // External HTTPS -> shell.openExternal + deny new BrowserWindow
    expect(handler({ url: 'https://example.com/auth/device?code=ABCD' })).toEqual({ action: 'deny' })
    expect(opened).toEqual(['https://example.com/auth/device?code=ABCD'])

    // WindowPortal about:blank / empty URL -> allow hardened popout
    const blankRes = handler({ url: 'about:blank' })
    expect(blankRes.action).toBe('allow')
    if (blankRes.action === 'allow') {
      expect(blankRes.overrideBrowserWindowOptions?.webPreferences).toMatchObject({
        contextIsolation: true,
        nodeIntegration: false,
      })
    }
    expect(handler({ url: '' }).action).toBe('allow')

    // Same-origin app route -> allow with preload
    const docsRes = handler({ url: 'editor://app/docs' })
    expect(docsRes.action).toBe('allow')
    if (docsRes.action === 'allow') {
      expect(docsRes.overrideBrowserWindowOptions?.webPreferences).toMatchObject({
        preload: '/app/preload.cjs',
        contextIsolation: true,
        nodeIntegration: false,
      })
    }

    // Unsafe protocols -> strictly denied without calling openExternal
    for (const bad of [
      'http://insecure.example.com',
      'file:///etc/passwd',
      'javascript:alert(1)',
      'data:text/html,<script>alert(1)</script>',
      'ftp://example.com/file',
      'not a valid url',
    ]) {
      expect(handler({ url: bad })).toEqual({ action: 'deny' })
    }
    expect(opened).toHaveLength(1)
  })
})

const { makeTempDir } = useTempDirTracker()

describe('writeBinaryFileAtomic & validateAbsoluteOutputFilePath (ARCH2-01)', () => {
  it('rejects relative, empty, null-byte, traversal, and directory paths', () => {
    for (const bad of [
      '',
      '   ',
      'relative/export.mp4',
      './export.mp4',
      '../escape.mp4',
      '/tmp/bad\0name.mp4',
      '/tmp/dir/../escape.mp4',
      '/tmp/trailing-dir/',
      '/',
    ]) {
      expect(() => validateAbsoluteOutputFilePath(bad)).toThrow()
    }
    if (process.platform === 'win32') {
      expect(() => validateAbsoluteOutputFilePath('C:\\')).toThrow()
      expect(() => validateAbsoluteOutputFilePath('C:\\dir\\')).toThrow()
      expect(() => validateAbsoluteOutputFilePath('C:\\dir\\..\\escape.mp4')).toThrow()
    }
  })

  it('writes binary bytes atomically, overwrites existing output, and leaves no temp files', async () => {
    const dir = await makeTempDir('write-binary-atomic-')
    const dest = path.join(dir, 'nested', 'smart-copy.mp4')
    const first = new Uint8Array([0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70])
    const res1 = await writeBinaryFileAtomic(dest, first)
    expect(res1).toEqual({ ok: true, bytesWritten: first.byteLength })
    expect(Array.from(await fs.readFile(dest))).toEqual(Array.from(first))

    const second = new Uint8Array([1, 2, 3, 4, 5])
    const res2 = await writeBinaryFileAtomic(dest, second)
    expect(res2).toEqual({ ok: true, bytesWritten: second.byteLength })
    expect(Array.from(await fs.readFile(dest))).toEqual(Array.from(second))

    const files = await fs.readdir(path.dirname(dest))
    expect(files).toEqual(['smart-copy.mp4'])
  })

  it('exposes files.writeBinaryFile and playback.setCameraView / setMulticamView through preload', async () => {
    const invoke = vi.fn(async (channel: string) => {
      if (channel === FILES_WRITE_BINARY_CHANNEL) return { ok: true, bytesWritten: 4 }
      return undefined
    })
    vi.doMock('electron', () => ({
      contextBridge: { exposeInMainWorld: vi.fn() },
      ipcRenderer: { on: vi.fn(), send: vi.fn(), invoke,
        sendSync: () => ({ offlineOnly: true, disabledOptionalFeatures: ['clap'] }) },
      sharedTexture: { setSharedTextureReceiver: vi.fn() },
      webUtils: { getPathForFile: vi.fn(() => '') },
    }))
    try {
      vi.resetModules()
      const { exposeHostBridge } = await import('./preload')
      const bridge = exposeHostBridge()
      expect(bridge.networkPolicy).toEqual({ offlineOnly: true, disabledOptionalFeatures: ['clap'] })

      const payload = new Uint8Array([10, 20, 30, 40])
      const writeRes = await bridge.files!.writeBinaryFile('/tmp/out.mp4', payload)
      expect(writeRes).toEqual({ ok: true, bytesWritten: 4 })
      expect(invoke).toHaveBeenCalledWith(FILES_WRITE_BINARY_CHANNEL, '/tmp/out.mp4', payload)

      const camOpts: CameraViewOptions = { viewPreset: 'top', showCameraWireframe: true }
      await bridge.playback.setCameraView!(camOpts)
      expect(invoke).toHaveBeenCalledWith(PLAYBACK_SET_CAMERA_VIEW_CHANNEL, camOpts)

      const multicam: MulticamViewSpec = { layout: '3x3', enabled: true }
      await bridge.playback.setMulticamView!(multicam)
      expect(invoke).toHaveBeenCalledWith(PLAYBACK_SET_MULTICAM_VIEW_CHANNEL, multicam)
    } finally {
      vi.doUnmock('electron')
    }
  })
})

describe('engine-worker camera/multicam forwarding (GPU2-03) and persistent sidecar manifest (P2-DATA-11)', () => {
  it('forwards setCameraView / setMulticamView defensively and persists render-queue sidecar SRT across worker restarts', async () => {
    const dir = await makeTempDir('worker-sidecars-')
    const storePath = path.join(dir, 'render-queue.json')
    const manifestPath = path.join(dir, 'render-queue-sidecars.json')
    const outVideoPath = path.join(dir, 'renders', 'scene.mp4')
    const outSrtPath = path.join(dir, 'renders', 'scene.srt')
    const srtBody = '1\n00:00:00,000 --> 00:00:01,500\nHello world\n'

    // Shared backing jobs state to simulate persisted render-queue.json across worker restarts.
    const persistedJobs: Array<{ id: string; status: string; outPath: string }> = []
    let queueSubscriber: (() => void) | null = null
    const cameraCalls: Array<string | null | undefined> = []
    const multicamCalls: Array<string | null | undefined> = []

    const createMockAddon = (withCameraMethods: boolean) => ({
      openProject: vi.fn(() => ({
        info: {
          frames: 30,
          width: 640,
          height: 360,
          rateNum: 30,
          rateDen: 1,
          ring: 4,
          pixelFormat: 'bgra',
          adapter: 'mock',
          surfaceIds: [1, 2, 3, 4],
          scopeSurfaceIds: [],
        },
        held: 0,
        gpuErrors: 0,
        releaseErrors: 0,
        failure: null,
        reseeks: 0,
        totalReseeks: 0,
        gpuAllocatedMb: 0,
        connect: vi.fn(),
        connectScopes: vi.fn(),
        documentSnapshot: vi.fn(),
        cacheStatus: () => ({
          cachedRanges: [],
          cachedFrames: 0,
          budgetBytes: 0,
          usedBytes: 0,
          active: false,
          state: 'idle',
          currentFrame: null,
          rangeStart: 0,
          rangeEnd: 0,
          totalFrames: 30,
          version: 0,
        }),
        ...(withCameraMethods
          ? {
              setCameraView: vi.fn((json?: string | null) => cameraCalls.push(json)),
              setMulticamView: vi.fn((json?: string | null) => multicamCalls.push(json)),
            }
          : {}),
        close: vi.fn(),
      })),
      EngineRenderQueue: class {
        snapshot() {
          return { version: 1, paused: true, jobs: persistedJobs.map((j) => ({ ...j })) }
        }
        enqueue(req: { outPath: string }) {
          const job = { id: `job-${persistedJobs.length + 1}`, status: 'queued', outPath: req.outPath }
          persistedJobs.push(job)
          return job
        }
        remove(jobId: string) {
          const idx = persistedJobs.findIndex((j) => j.id === jobId)
          if (idx >= 0) persistedJobs.splice(idx, 1)
          return idx >= 0
        }
        cancel(jobId: string) {
          const job = persistedJobs.find((j) => j.id === jobId)
          if (job) job.status = 'cancelled'
          return Boolean(job)
        }
        clearCompleted() {
          const before = persistedJobs.length
          for (let i = persistedJobs.length - 1; i >= 0; i -= 1) {
            if (persistedJobs[i]!.status === 'completed' || persistedJobs[i]!.status === 'cancelled') {
              persistedJobs.splice(i, 1)
            }
          }
          return before - persistedJobs.length
        }
        clearAll() {
          const count = persistedJobs.length
          persistedJobs.length = 0
          return count
        }
        subscribe(cb: () => void) {
          queueSubscriber = cb
        }
        close() {}
      },
      engineCounts: () => ({ threads: 0, decoders: 0, leases: 0 }),
    })

    const runWorkerSession = async (
      mockAddon: ReturnType<typeof createMockAddon>,
      fn: (port: EventEmitter & { postMessage: ReturnType<typeof vi.fn> }) => Promise<void>,
    ) => {
      const port = new EventEmitter() as EventEmitter & { postMessage: ReturnType<typeof vi.fn> }
      port.postMessage = vi.fn()
      const origParentPort = (process as unknown as { parentPort?: unknown }).parentPort
      const origAddon = process.env.EDITOR_ENGINE_ADDON
      vi.doMock('node:module', () => ({ createRequire: () => () => mockAddon }))
      try {
        ;(process as unknown as { parentPort: unknown }).parentPort = port
        process.env.EDITOR_ENGINE_ADDON = '/mock/addon.node'
        vi.resetModules()
        await import('./engine-worker')
        await fn(port)
      } finally {
        ;(process as unknown as { parentPort?: unknown }).parentPort = origParentPort
        if (origAddon === undefined) delete process.env.EDITOR_ENGINE_ADDON
        else process.env.EDITOR_ENGINE_ADDON = origAddon
        vi.doUnmock('node:module')
      }
    }

    // Session 1: verify camera/multicam forwarding + enqueue queued sidecar job + shutdown worker.
    await runWorkerSession(createMockAddon(true), async (port) => {
      port.emit('message', {
        data: {
          type: 'open',
          id: 1,
          project: '{}',
          revision: 1,
          media: {},
          ring: 4,
          playerWidth: 640,
          playerHeight: 360,
          devicePixelRatio: 1,
        },
      })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'opened', id: 1 })))

      const camJson = JSON.stringify({ viewPreset: 'front', showCameraWireframe: true })
      port.emit('message', { data: { type: 'setCameraView', id: 2, optionsJson: camJson } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith({ type: 'setCameraViewResult', id: 2 }))

      const mcJson = JSON.stringify({ layout: '2x2' })
      port.emit('message', { data: { type: 'setMulticamView', id: 3, specJson: mcJson } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith({ type: 'setMulticamViewResult', id: 3 }))

      expect(cameraCalls).toEqual([camJson])
      expect(multicamCalls).toEqual([mcJson])

      // Enqueue two sidecar jobs: job-1 will survive restart and complete; job-2 will be removed.
      port.emit('message', {
        data: {
          type: 'renderQueueEnqueue',
          id: 4,
          storePath,
          spec: {
            name: 'Scene 1',
            projectJson: '{}',
            mediaFiles: {},
            outPath: outVideoPath,
            codec: 'h264',
            audioCodec: 'aac',
            sidecarSrtPath: outSrtPath,
            sidecarSrtContent: srtBody,
          },
        },
      })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'renderQueueEnqueueResult', id: 4 })),
      )
      port.emit('message', {
        data: {
          type: 'renderQueueEnqueue',
          id: 5,
          storePath,
          spec: {
            name: 'Scene 2',
            projectJson: '{}',
            mediaFiles: {},
            outPath: path.join(dir, 'renders', 'scene2.mp4'),
            codec: 'h264',
            audioCodec: 'aac',
            sidecarSrtContent: srtBody,
          },
        },
      })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'renderQueueEnqueueResult', id: 5 })),
      )

      // Removing job-2 prunes only job-2 from the persisted manifest.
      port.emit('message', { data: { type: 'renderQueueRemove', id: 6, storePath, jobId: 'job-2' } })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'renderQueueRemoveResult', id: 6 })),
      )

      expect(existsSync(manifestPath)).toBe(true)
      const persistedBeforeRestart = JSON.parse(readFileSync(manifestPath, 'utf8')) as {
        version: number
        entries: Record<string, { path: string; content: string; overwrite: boolean }>
      }
      expect(Object.keys(persistedBeforeRestart.entries)).toEqual(['job-1'])
      expect(persistedBeforeRestart.entries['job-1']?.path).toBe(outSrtPath)

      // Simulate worker shutdown (must NOT delete persisted manifest on disk).
      port.emit('message', { data: { type: 'close', id: 7, viewers: true } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'closed', id: 7 })))
      expect(JSON.parse(readFileSync(manifestPath, 'utf8')).entries['job-1']).toBeDefined()
    })

    // Session 2: fresh worker (also testing defensive optional call when native methods absent).
    await runWorkerSession(createMockAddon(false), async (port) => {
      port.emit('message', {
        data: {
          type: 'open',
          id: 10,
          project: '{}',
          revision: 1,
          media: {},
          ring: 4,
          playerWidth: 640,
          playerHeight: 360,
          devicePixelRatio: 1,
        },
      })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'opened', id: 10 })))

      // Defensive call on addon without setCameraView / setMulticamView resolves cleanly.
      port.emit('message', { data: { type: 'setCameraView', id: 11, optionsJson: null } })
      port.emit('message', { data: { type: 'setMulticamView', id: 12, specJson: null } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith({ type: 'setCameraViewResult', id: 11 }))
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith({ type: 'setMulticamViewResult', id: 12 }))

      // Open render queue -> loads persisted manifest -> mark job-1 completed -> writes .srt & prunes manifest!
      port.emit('message', { data: { type: 'renderQueueSnapshot', id: 13, storePath } })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'renderQueueSnapshotResult', id: 13 })),
      )
      // A late collision must remain untouched. Only retry publication once it is resolved.
      await fs.mkdir(path.dirname(outSrtPath), { recursive: true })
      await fs.writeFile(outSrtPath, 'Existing captions')
      persistedJobs[0]!.status = 'completed'
      queueSubscriber?.()
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({
        type: 'renderQueueSnapshot',
        snapshot: expect.objectContaining({ jobs: [
          expect.objectContaining({ id: 'job-1', status: 'failed', error: expect.stringContaining('SRT') }),
        ] }),
      })))
      expect(await fs.readFile(outSrtPath, 'utf8')).toBe('Existing captions')
      expect(JSON.parse(readFileSync(manifestPath, 'utf8')).entries['job-1']).toBeDefined()
      await fs.unlink(outSrtPath)
      port.emit('message', { data: { type: 'renderQueueRetry', id: 15, storePath, jobId: 'job-1' } })
      await vi.waitFor(async () => {
        expect(JSON.parse(readFileSync(manifestPath, 'utf8')).entries).toEqual({})
        expect(existsSync(outSrtPath)).toBe(true)
        expect(await fs.readFile(outSrtPath, 'utf8')).toBe(srtBody)
      })
      const persistedAfterComplete = JSON.parse(readFileSync(manifestPath, 'utf8')) as {
        entries: Record<string, unknown>
      }
      expect(persistedAfterComplete.entries).toEqual({})

      port.emit('message', { data: { type: 'close', id: 14, viewers: true } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'closed', id: 14 })))
    })
  })

  it('flags playbackNeedsReopen on sessionDelta when syncFromSession rejects a canvas size change', async () => {
    const { handleSessionMessage } = await import('./engine-worker-session')
    const posted: Array<Record<string, unknown>> = []
    const replies: Array<Record<string, unknown>> = []
    const ctx = {
      addon: {},
      port: { postMessage: (msg: Record<string, unknown>) => posted.push(msg) },
      state: {
        generation: 7,
        activeCompositionId: null,
        session: {
          applyCommand: () =>
            JSON.stringify({
              revision: 2,
              command: 'setProjectMetadata',
              compositionId: null,
              changes: ['metadata'],
              affectedItemIds: [],
              affectedFrameRanges: [],
            }),
          undo: () =>
            JSON.stringify({
              revision: 3,
              command: 'undo',
              compositionId: null,
              changes: ['metadata'],
              affectedItemIds: [],
              affectedFrameRanges: [],
            }),
        },
        playback: {
          syncFromSession: () => {
            throw new Error(
              "the project's size changed from 1080x1920 to 1920x1080: a playback is opened again for that",
            )
          },
        },
      },
    }

    handleSessionMessage(
      ctx as never,
      { type: 'applyCommand', commandJson: '{"op":"setProjectMetadata","width":1920,"height":1080}', sessionEpoch: 1 },
      (payload) => replies.push(payload),
    )
    expect(posted[0]).toMatchObject({
      type: 'sessionDelta',
      openGeneration: 7,
      delta: { revision: 2, playbackNeedsReopen: true },
    })
    expect(replies[0]).toMatchObject({
      type: 'applyCommandResult',
      delta: { revision: 2, playbackNeedsReopen: true },
    })

    handleSessionMessage(
      ctx as never,
      { type: 'undo', sessionEpoch: 1 },
      (payload) => replies.push(payload),
    )
    expect(posted[1]).toMatchObject({
      type: 'sessionDelta',
      openGeneration: 7,
      delta: { revision: 3, playbackNeedsReopen: true },
    })
  })
})

describe('read-only OperationPolicy enforcement across bridge, workspace, media, and document IPC', () => {
  it('blocks render queue exports, pauses pre-expiry queued jobs on startup, and blocks Smart Copy & interchange exports while keeping reads allowed', async () => {
    const dir = await makeTempDir('bridge-policy-')
    const storePath = path.join(dir, 'render-queue.json')
    await fs.writeFile(
      storePath,
      JSON.stringify({ version: 1, paused: false, jobs: [{ id: 'rq-1', status: 'queued' }] }),
    )

    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const hostMock = {
      renderQueueSnapshot: vi.fn(async () => ({ version: 1, paused: true, jobs: [{ id: 'rq-1', status: 'queued' }] })),
      renderQueueEnqueue: vi.fn(async () => ({ id: 'rq-2' })),
      renderQueueRetry: vi.fn(async () => true),
      renderQueueSetPaused: vi.fn(async () => undefined),
      renderQueueRemove: vi.fn(async () => true),
      renderQueueCancel: vi.fn(async () => true),
      renderQueueClearCompleted: vi.fn(async () => 1),
      renderQueueClearAll: vi.fn(async () => 1),
      interchangeExport: vi.fn(async () => ({ format: 'otio', bytes: new Uint8Array(), warnings: [] })),
      interchangeExportFile: vi.fn(async () => []),
      interchangeImport: vi.fn(async () => ({ format: 'otio', name: 'x', projectJson: '{}', warnings: [] })),
    }
    const deniedPolicy = {
      authorizeOperation: vi.fn(async () => ({ allowed: false, reason: 'expired' })),
    }

    registerExtendedBridgeIpc({
      ipcMain: { handle: (ch: string, fn: (...args: unknown[]) => unknown) => handlers.set(ch, fn) } as never,
      getHost: () => hostMock as never,
      modelsRoot: path.join(dir, 'models'),
      policy: deniedPolicy,
      renderQueueStorePath: storePath,
    })

    // Startup policy check pauses persisted render-queue.json before any job can run.
    await vi.waitFor(async () => {
      const persisted = JSON.parse(await fs.readFile(storePath, 'utf8')) as { paused: boolean }
      expect(persisted.paused).toBe(true)
    })
    expect(hostMock.renderQueueSetPaused).toHaveBeenCalledWith(true)

    // Mutating / export operations are rejected.
    await expect(
      handlers.get(RENDER_QUEUE_ENQUEUE_CHANNEL)?.({}, { outPath: path.join(dir, 'out.mp4') }),
    ).rejects.toThrow('expired')
    await expect(handlers.get(RENDER_QUEUE_RETRY_CHANNEL)?.({}, 'rq-1')).rejects.toThrow('expired')
    await expect(handlers.get(RENDER_QUEUE_SET_PAUSED_CHANNEL)?.({}, false)).rejects.toThrow('expired')
    expect(hostMock.renderQueueEnqueue).not.toHaveBeenCalled()
    expect(hostMock.renderQueueRetry).not.toHaveBeenCalled()
    expect(hostMock.renderQueueSetPaused).not.toHaveBeenCalledWith(false)

    const smartCopyOut = path.join(dir, 'smart-copy.mp4')
    await expect(
      handlers.get(FILES_WRITE_BINARY_CHANNEL)?.({}, smartCopyOut, new Uint8Array([1, 2, 3])),
    ).rejects.toThrow('expired')
    expect(existsSync(smartCopyOut)).toBe(false)

    await expect(handlers.get(INTERCHANGE_EXPORT_CHANNEL)?.({}, '{}', 'otio')).rejects.toThrow('expired')
    await expect(
      handlers.get(INTERCHANGE_EXPORT_FILE_CHANNEL)?.({}, '{}', path.join(dir, 'out.otio'), 'otio'),
    ).rejects.toThrow('expired')
    expect(hostMock.interchangeExport).not.toHaveBeenCalled()
    expect(hostMock.interchangeExportFile).not.toHaveBeenCalled()

    // Reading, pausing, cancelling, and removing existing queue entries still succeed.
    expect(await handlers.get(RENDER_QUEUE_SNAPSHOT_CHANNEL)?.({})).toMatchObject({ paused: true })
    await expect(handlers.get(RENDER_QUEUE_SET_PAUSED_CHANNEL)?.({}, true)).resolves.toBeUndefined()
    expect(await handlers.get(RENDER_QUEUE_CANCEL_CHANNEL)?.({}, 'rq-1')).toBe(true)
    expect(await handlers.get(RENDER_QUEUE_REMOVE_CHANNEL)?.({}, 'rq-1')).toBe(true)
  })

  it('blocks workspace mutations, renderProjectFrame, proxy generation, and document mutations while allowing reads', async () => {
    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const listeners = new Map<string, (...args: unknown[]) => unknown>()
    const ipcMain = {
      handle: (ch: string, fn: (...args: unknown[]) => unknown) => handlers.set(ch, fn),
      on: (ch: string, fn: (...args: unknown[]) => unknown) => listeners.set(ch, fn),
      removeHandler: vi.fn(),
    }
    const deniedPolicy = {
      authorizeOperation: vi.fn(async () => ({ allowed: false, reason: 'expired' })),
    }
    const workspaceFsMock = {
      getState: vi.fn(async () => ({ activePath: '/ws', recentPaths: [] })),
      readBytes: vi.fn(async () => new Uint8Array([9])),
      readText: vi.fn(async () => '{"id":"p1"}'),
      writeBytes: vi.fn(async () => undefined),
      writeText: vi.fn(async () => undefined),
      writeProjectJsonChecked: vi.fn(async () => undefined),
      stat: vi.fn(async () => ({ exists: true, isFile: true, isDirectory: false, size: 10, mtimeMs: 1 })),
      list: vi.fn(async () => [{ name: 'existing.mp4', kind: 'file' }]),
      ensureDir: vi.fn(async () => undefined),
      remove: vi.fn(async () => undefined),
      resolvePath: vi.fn(async (rel: string) => `/ws/${rel}`),
      statPaths: vi.fn(async () => ({ '/ws/exports/existing.mp4': { size: 10, mtimeMs: 1 } })),
      getCacheDir: () => '/cache',
    }
    const hostMock = {
      probeMedia: vi.fn(async () => ({ width: 1920, height: 1080 })),
      generateProxy: vi.fn(async () => ({ path: '/cache/p.mp4' })),
      renderProjectFrame: vi.fn(async () => 'data:image/png;base64,AA=='),
      startExport: vi.fn(async () => 'job-1'),
      documentSnapshot: vi.fn(),
      documentPatch: vi.fn(),
      previewCommand: vi.fn(),
      clearPreviewPatch: vi.fn(),
    }

    const wsIpc = registerWorkspaceIpc({
      ipcMain: ipcMain as never,
      dialog: {} as never,
      workspaceFs: workspaceFsMock as never,
      getWindow: () => null,
      getHost: () => hostMock as never,
      policy: deniedPolicy,
    })
    registerMediaIpc({
      ipcMain: ipcMain as never,
      workspaceFs: workspaceFsMock as never,
      getHost: () => hostMock as never,
      policy: deniedPolicy,
    })
    registerDocumentIpc(ipcMain as never, () => hostMock, (media) => media ?? {}, deniedPolicy)

    try {
      for (const rel of ['media/m1/clip.mp4', 'index.json', 'projects/p1/backups/snap.json', 'exports/out.mp4']) {
        await expect(handlers.get(WORKSPACE_WRITE_BYTES_CHANNEL)?.({}, rel, new Uint8Array([1]))).rejects.toThrow('expired')
        await expect(handlers.get(WORKSPACE_WRITE_TEXT_CHANNEL)?.({}, rel, '{}')).rejects.toThrow('expired')
        await expect(handlers.get(WORKSPACE_REMOVE_CHANNEL)?.({}, rel, { recursive: true })).rejects.toThrow('expired')
      }
      await expect(handlers.get(WORKSPACE_ENSURE_DIR_CHANNEL)?.({}, 'exports')).rejects.toThrow('expired')
      await expect(
        handlers.get(WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL)?.({}, 'projects/p1/project.json', '{}'),
      ).rejects.toThrow('expired')
      await expect(handlers.get(MEDIA_RENDER_PROJECT_FRAME_CHANNEL)?.({}, '{}', 0)).rejects.toThrow('expired')
      await expect(handlers.get(MEDIA_PROXY_GENERATE_CHANNEL)?.({}, 'm1', '/src.mp4')).rejects.toThrow('expired')
      await expect(handlers.get(EXPORT_START_CHANNEL)?.({}, { outPath: '/tmp/out.mp4' })).rejects.toThrow('expired')

      expect(workspaceFsMock.writeBytes).not.toHaveBeenCalled()
      expect(workspaceFsMock.writeText).not.toHaveBeenCalled()
      expect(workspaceFsMock.writeProjectJsonChecked).not.toHaveBeenCalled()
      expect(workspaceFsMock.remove).not.toHaveBeenCalled()
      expect(workspaceFsMock.ensureDir).not.toHaveBeenCalled()
      expect(hostMock.renderProjectFrame).not.toHaveBeenCalled()
      expect(hostMock.generateProxy).not.toHaveBeenCalled()
      expect(hostMock.startExport).not.toHaveBeenCalled()

      // Read-only workspace inspection, backup reads, and existing render reads still succeed.
      expect(await handlers.get(WORKSPACE_READ_TEXT_CHANNEL)?.({}, 'projects/p1/project.json')).toBe('{"id":"p1"}')
      expect(await handlers.get(WORKSPACE_READ_BYTES_CHANNEL)?.({}, 'projects/p1/exports/existing.mp4')).toEqual(new Uint8Array([9]))
      expect(await handlers.get(WORKSPACE_STAT_CHANNEL)?.({}, 'projects/p1/backups/snap.json')).toMatchObject({ exists: true })
      expect(await handlers.get(WORKSPACE_LIST_CHANNEL)?.({}, 'projects/p1/exports')).toHaveLength(1)
      expect(await handlers.get(WORKSPACE_RESOLVE_PATH_CHANNEL)?.({}, 'media/m1/clip.mp4')).toBe('/ws/media/m1/clip.mp4')
      expect(await handlers.get(FILES_STAT_PATHS_CHANNEL)?.({}, ['/ws/exports/existing.mp4'])).toHaveProperty('/ws/exports/existing.mp4')
      expect(await handlers.get(MEDIA_PROBE_CHANNEL)?.({}, '/ws/media/m1/clip.mp4')).toMatchObject({ width: 1920 })

      // Document mutations are dropped when expired; clearing stale previews remains allowed.
      listeners.get(DOCUMENT_SNAPSHOT_CHANNEL)?.({}, { text: '{}', revision: 2 })
      listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{}', revision: 3 })
      listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{}' })
      listeners.get(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL)?.({}, 'comp-1')
      await new Promise((resolve) => setImmediate(resolve))
      expect(hostMock.documentSnapshot).not.toHaveBeenCalled()
      expect(hostMock.documentPatch).not.toHaveBeenCalled()
      expect(hostMock.previewCommand).not.toHaveBeenCalled()
      expect(hostMock.clearPreviewPatch).toHaveBeenCalledWith('comp-1')
    } finally {
      wsIpc.dispose()
    }
  })
})

describe('registerDocumentIpc async authorization coalescing and ordering', () => {
  function setupControlledDocumentIpc() {
    const listeners = new Map<string, (...args: unknown[]) => unknown>()
    const events: string[] = []
    const hostMock = {
      documentSnapshot: vi.fn((text: string, revision: number, media?: Record<string, string>) => {
        events.push(`snapshot:${revision}:${text}:${JSON.stringify(media ?? {})}`)
      }),
      documentPatch: vi.fn((text: string, revision: number, media?: Record<string, string>) => {
        events.push(`patch:${revision}:${text}:${JSON.stringify(media ?? {})}`)
      }),
      previewCommand: vi.fn((commandJson: string, compositionId?: string) => {
        events.push(`preview:${commandJson}:${compositionId ?? 'root'}`)
      }),
      clearPreviewPatch: vi.fn((compositionId?: string) => {
        events.push(`clear:${compositionId ?? 'root'}`)
      }),
    }
    const pendingAuth: Array<{
      resolve: (decision: { allowed: boolean; reason?: string }) => void
      reject: (err: Error) => void
    }> = []
    let inFlight = 0
    let maxInFlight = 0
    const authorizeOperation = vi.fn(
      () =>
        new Promise<{ allowed: boolean; reason?: string }>((resolve, reject) => {
          inFlight += 1
          maxInFlight = Math.max(maxInFlight, inFlight)
          pendingAuth.push({
            resolve: (decision) => {
              inFlight -= 1
              resolve(decision)
            },
            reject: (err) => {
              inFlight -= 1
              reject(err)
            },
          })
        }),
    )

    registerDocumentIpc(
      { on: (ch: string, fn: (...args: unknown[]) => unknown) => listeners.set(ch, fn) } as never,
      () => hostMock,
      (media) => ({ base: '/base.mp4', ...(media ?? {}) }),
      { authorizeOperation },
    )

    const settle = () => new Promise<void>((resolve) => setImmediate(resolve))
    return {
      listeners,
      events,
      hostMock,
      pendingAuth,
      authorizeOperation,
      getMaxInFlight: () => maxInFlight,
      settle,
    }
  }

  it('runs clearPreviewPatch synchronously and drops stale previewCommand and patches when clear overtakes in-flight authorize', async () => {
    const { listeners, events, hostMock, pendingAuth, authorizeOperation, settle } = setupControlledDocumentIpc()

    // 1. Stale previewCommand + clearPreviewPatch(matching compositionId)
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"op":"drag","x":10}', compositionId: 'comp-1' })
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"ops":[{"x":1}]}', revision: 2 })
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"op":"drag","x":20}', compositionId: 'comp-1' })
    expect(authorizeOperation).toHaveBeenCalledTimes(1)
    expect(hostMock.clearPreviewPatch).not.toHaveBeenCalled()

    listeners.get(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL)?.({}, 'comp-1')
    expect(hostMock.clearPreviewPatch).toHaveBeenCalledTimes(1)
    expect(hostMock.clearPreviewPatch).toHaveBeenCalledWith('comp-1')

    pendingAuth.shift()!.resolve({ allowed: true })
    await settle()
    expect(hostMock.documentPatch).not.toHaveBeenCalled()
    expect(hostMock.previewCommand).not.toHaveBeenCalled()
    expect(events).toEqual(['clear:comp-1'])

    // 2. Stale patches + clearPreviewPatch(null / undefined), followed by a new post-clear previewCommand
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"ops":[{"x":2}]}', revision: 3 })
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"ops":[{"x":3}]}', revision: 4 })
    listeners.get(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL)?.({}, null)
    expect(hostMock.clearPreviewPatch).toHaveBeenLastCalledWith(undefined)

    // New preview arriving after clear while the earlier authorize is still in flight applies after clear
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"op":"drag","x":99}', compositionId: 'comp-2' })
    expect(authorizeOperation).toHaveBeenCalledTimes(2)

    pendingAuth.shift()!.resolve({ allowed: true })
    await settle()
    expect(hostMock.documentPatch).not.toHaveBeenCalled()
    expect(hostMock.previewCommand).toHaveBeenCalledTimes(1)
    expect(hostMock.previewCommand).toHaveBeenCalledWith('{"op":"drag","x":99}', 'comp-2')
    expect(events).toEqual(['clear:comp-1', 'clear:root', 'preview:{"op":"drag","x":99}:comp-2'])
  })

  it('coalesces high-frequency previewCommand and documentPatch bursts to at most one in-flight authorize call while preserving valid order', async () => {
    const { listeners, hostMock, pendingAuth, authorizeOperation, getMaxInFlight, settle } = setupControlledDocumentIpc()

    // Burst 1: 60 previewCommand events while authorize is pending -> 1 authorize, latest command only
    for (let i = 1; i <= 60; i += 1) {
      listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: `{"step":${i}}`, compositionId: 'comp-1' })
    }
    expect(authorizeOperation).toHaveBeenCalledTimes(1)
    expect(getMaxInFlight()).toBe(1)

    pendingAuth.shift()!.resolve({ allowed: true })
    await settle()
    expect(hostMock.previewCommand).toHaveBeenCalledTimes(1)
    expect(hostMock.previewCommand).toHaveBeenCalledWith('{"step":60}', 'comp-1')

    // Burst 2: 50 incremental documentPatch events while authorize is pending -> 1 authorize, all patches in FIFO order
    for (let i = 1; i <= 50; i += 1) {
      listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: `{"p":${i}}`, revision: i + 1 })
    }
    expect(authorizeOperation).toHaveBeenCalledTimes(2)
    expect(getMaxInFlight()).toBe(1)

    pendingAuth.shift()!.resolve({ allowed: true })
    await settle()
    expect(hostMock.documentPatch).toHaveBeenCalledTimes(50)
    expect(hostMock.documentPatch.mock.calls[0]).toEqual(['{"p":1}', 2, { base: '/base.mp4' }])
    expect(hostMock.documentPatch.mock.calls[49]).toEqual(['{"p":50}', 51, { base: '/base.mp4' }])
    expect(getMaxInFlight()).toBe(1)
  })

  it('drops all buffered edits cleanly when authorize denies or rejects and recovers on subsequent allowed edit', async () => {
    const { listeners, hostMock, pendingAuth, authorizeOperation, settle } = setupControlledDocumentIpc()

    listeners.get(DOCUMENT_SNAPSHOT_CHANNEL)?.({}, { text: '{"snap":1}', revision: 1 })
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"p":1}', revision: 2 })
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"cmd":1}', compositionId: 'comp-1' })
    expect(authorizeOperation).toHaveBeenCalledTimes(1)

    pendingAuth.shift()!.resolve({ allowed: false, reason: 'expired' })
    await settle()
    expect(hostMock.documentSnapshot).not.toHaveBeenCalled()
    expect(hostMock.documentPatch).not.toHaveBeenCalled()
    expect(hostMock.previewCommand).not.toHaveBeenCalled()

    // Rejected authorize promise also drops buffered edits cleanly
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"cmd":2}' })
    pendingAuth.shift()!.reject(new Error('policy unavailable'))
    await settle()
    expect(hostMock.previewCommand).not.toHaveBeenCalled()

    // Subsequent edit after policy allows succeeds normally
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"cmd":3}', compositionId: 'comp-1' })
    pendingAuth.shift()!.resolve({ allowed: true })
    await settle()
    expect(hostMock.previewCommand).toHaveBeenCalledTimes(1)
    expect(hostMock.previewCommand).toHaveBeenCalledWith('{"cmd":3}', 'comp-1')
  })

  it('lets newer snapshots supersede earlier buffered snapshots, patches, and previews while keeping subsequent patches in order', async () => {
    const { listeners, events, hostMock, pendingAuth, authorizeOperation, settle } = setupControlledDocumentIpc()

    listeners.get(DOCUMENT_SNAPSHOT_CHANNEL)?.({}, { text: '{"v":1}', revision: 1, media: { a: '/a.mp4' } })
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"p":"old"}', revision: 2 })
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"old":true}' })
    listeners.get(DOCUMENT_SNAPSHOT_CHANNEL)?.({}, { text: '{"v":2}', revision: 3, media: { b: '/b.mp4' } })
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"p":"next-1"}', revision: 4 })
    listeners.get(DOCUMENT_PATCH_CHANNEL)?.({}, { text: '{"p":"next-2"}', revision: 5, media: { c: '/c.mp4' } })
    listeners.get(DOCUMENT_PREVIEW_COMMAND_CHANNEL)?.({}, { commandJson: '{"live":true}', compositionId: 'comp-9' })
    expect(authorizeOperation).toHaveBeenCalledTimes(1)

    pendingAuth.shift()!.resolve({ allowed: true })
    await settle()

    expect(hostMock.documentSnapshot).toHaveBeenCalledTimes(1)
    expect(hostMock.documentPatch).toHaveBeenCalledTimes(2)
    expect(hostMock.previewCommand).toHaveBeenCalledTimes(1)
    expect(events).toEqual([
      'snapshot:3:{"v":2}:{"base":"/base.mp4","b":"/b.mp4"}',
      'patch:4:{"p":"next-1"}:{"base":"/base.mp4"}',
      'patch:5:{"p":"next-2"}:{"base":"/base.mp4","c":"/c.mp4"}',
      'preview:{"live":true}:comp-9',
    ])
  })
})
