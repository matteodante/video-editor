import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it, vi } from 'vitest'
import {
  EDITOR_COMMAND_OPS,
  type AudioStripTelemetry,
  type EditorCommand,
  type ExportJobRequest,
} from '@editor/host-bridge'
import { createWindowOpenHandler, registerExtendedBridgeIpc } from './bridge-ipc'
import {
  AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL,
  AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL,
  AUDIO_PLUGINS_PROBE_CHANNEL,
  AUDIO_PLUGINS_SCAN_CHANNEL,
  COLOR_COMPUTE_SHOT_MATCH_CHANNEL,
  INTERCHANGE_EXPORT_CHANNEL,
  INTERCHANGE_EXPORT_FILE_CHANNEL,
  INTERCHANGE_IMPORT_CHANNEL,
  INTERCHANGE_IMPORT_FILE_CHANNEL,
  MULTICAM_GRID_HIT_TEST_CHANNEL,
  MULTICAM_SYNC_AUDIO_CHANNEL,
  MULTICAM_SYNC_TIMECODE_CHANNEL,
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

const here = path.dirname(fileURLToPath(import.meta.url))
const rustCommandsModPath = path.resolve(here, '../../../../crates/editor-core/src/commands/mod.rs')

describe('HostBridge EditorCommand parity (ARCH-06 / ARCH-05 / UX-13 / ARCH-09)', () => {
  it('covers 100% of Rust COMMAND_CATALOG ops plus setEffectEnabled', () => {
    const source = readFileSync(rustCommandsModPath, 'utf8')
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
      { op: 'setEffectEnabled', item_id: 'clip-1', effect_id: 'fx-1', enabled: false },
      { op: 'updateEffectParam', item_id: 'clip-1', effect_id: 'fx-1', param: 'gain', value: 1.5 },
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
    expect(typedCommands.length).toBe(33)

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
  })
})

describe('createWindowOpenHandler (UX-04)', () => {
  it('opens safe https URLs externally, allows controlled WindowPortal and same-origin popouts, and denies unsafe protocols', () => {
    const opened: string[] = []
    const handler = createWindowOpenHandler({
      appScheme: 'droneclean',
      preloadPath: '/app/preload.cjs',
      openExternal: async (url) => {
        opened.push(url)
      },
    })

    // External HTTPS -> shell.openExternal + deny new BrowserWindow
    expect(handler({ url: 'https://droneclean.app/auth/device?code=ABCD' })).toEqual({ action: 'deny' })
    expect(opened).toEqual(['https://droneclean.app/auth/device?code=ABCD'])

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
    const docsRes = handler({ url: 'droneclean://app/docs' })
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
