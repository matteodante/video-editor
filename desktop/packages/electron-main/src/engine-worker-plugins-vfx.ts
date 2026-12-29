import type { NativeAudioPluginWindowHost, WorkerContext, WorkerReply } from './engine-worker-types'

function toBuffer(raw: unknown, label: string): Buffer {
  if (Buffer.isBuffer(raw)) return raw
  if (raw instanceof Uint8Array) return Buffer.from(raw.buffer, raw.byteOffset, raw.byteLength)
  if (raw instanceof ArrayBuffer) return Buffer.from(raw)
  if (ArrayBuffer.isView(raw)) return Buffer.from(raw.buffer, raw.byteOffset, raw.byteLength)
  if (Array.isArray(raw)) return Buffer.from(raw as number[])
  throw new Error(`${label} must be a byte buffer`)
}

function ensureAudioPluginWindowHost(ctx: WorkerContext): NativeAudioPluginWindowHost {
  const { addon, state } = ctx
  if (state.audioPluginWindowHost) return state.audioPluginWindowHost
  if (typeof addon.AudioPluginWindowHost !== 'function') {
    throw new Error('AudioPluginWindowHost is not supported by this native addon')
  }
  state.audioPluginWindowHost = new addon.AudioPluginWindowHost()
  return state.audioPluginWindowHost
}

export async function handlePluginsAndVfxMessage(
  ctx: WorkerContext,
  msg: Record<string, unknown>,
  reply: WorkerReply,
): Promise<boolean> {
  const { addon, state } = ctx
  switch (msg.type) {
    case 'computeShotColorMatch': {
      if (typeof addon.computeShotColorMatch !== 'function') {
        throw new Error('computeShotColorMatch is not supported by this native addon')
      }
      const sourceBuf = toBuffer(msg.sourceRgba, 'sourceRgba')
      const referenceBuf = toBuffer(msg.referenceRgba, 'referenceRgba')
      const result = addon.computeShotColorMatch(sourceBuf, referenceBuf)
      reply({ type: 'computeShotColorMatchResult', result })
      return true
    }
    case 'audioPluginDefaultSearchPaths': {
      if (typeof addon.audioPluginDefaultSearchPaths !== 'function') {
        throw new Error('audioPluginDefaultSearchPaths is not supported by this native addon')
      }
      reply({ type: 'audioPluginDefaultSearchPathsResult', paths: addon.audioPluginDefaultSearchPaths() })
      return true
    }
    case 'scanAudioPlugins': {
      if (typeof addon.scanAudioPlugins !== 'function') {
        throw new Error('scanAudioPlugins is not supported by this native addon')
      }
      const extraDirs = Array.isArray(msg.extraDirs) ? msg.extraDirs.map(String) : undefined
      const includeDefaults = typeof msg.includeDefaults === 'boolean' ? msg.includeDefaults : undefined
      const outOfProcess = typeof msg.outOfProcess === 'boolean' ? msg.outOfProcess : undefined
      const report = await addon.scanAudioPlugins(extraDirs, includeDefaults, outOfProcess)
      reply({ type: 'scanAudioPluginsResult', report })
      return true
    }
    case 'probeAudioPlugin': {
      if (typeof addon.probeAudioPlugin !== 'function') {
        throw new Error('probeAudioPlugin is not supported by this native addon')
      }
      const plugins = addon.probeAudioPlugin(
        String(msg.path ?? ''),
        typeof msg.format === 'string' ? msg.format : undefined,
        typeof msg.outOfProcess === 'boolean' ? msg.outOfProcess : undefined,
      )
      reply({ type: 'probeAudioPluginResult', plugins })
      return true
    }
    case 'computeAudioPdc': {
      if (typeof addon.computeAudioPdc !== 'function') {
        throw new Error('computeAudioPdc is not supported by this native addon')
      }
      const plan = addon.computeAudioPdc(Array.isArray(msg.strips) ? msg.strips : [])
      reply({ type: 'computeAudioPdcResult', plan })
      return true
    }
    case 'audioPluginOpenWindow': {
      const hostWin = ensureAudioPluginWindowHost(ctx)
      const record = hostWin.openWindow(
        String(msg.stripId ?? ''),
        String(msg.slotId ?? ''),
        String(msg.pluginName ?? ''),
        String(msg.platform ?? ''),
        String(msg.handle ?? ''),
        typeof msg.width === 'number' ? msg.width : undefined,
        typeof msg.height === 'number' ? msg.height : undefined,
        typeof msg.resizable === 'boolean' ? msg.resizable : undefined,
      )
      reply({ type: 'audioPluginOpenWindowResult', record })
      return true
    }
    case 'audioPluginResizeWindow': {
      const hostWin = ensureAudioPluginWindowHost(ctx)
      const record = hostWin.resizeWindow(
        String(msg.stripId ?? ''),
        String(msg.slotId ?? ''),
        Number(msg.width ?? 0),
        Number(msg.height ?? 0),
      )
      reply({ type: 'audioPluginResizeWindowResult', record })
      return true
    }
    case 'audioPluginCloseWindow': {
      const closed = state.audioPluginWindowHost
        ? state.audioPluginWindowHost.closeWindow(String(msg.stripId ?? ''), String(msg.slotId ?? ''))
        : false
      reply({ type: 'audioPluginCloseWindowResult', closed })
      return true
    }
    case 'audioPluginListWindows': {
      const windows = state.audioPluginWindowHost ? state.audioPluginWindowHost.listWindows() : []
      reply({ type: 'audioPluginListWindowsResult', windows })
      return true
    }
    case 'scanOfxPlugins': {
      if (typeof addon.scanOfxPlugins !== 'function') {
        throw new Error('scanOfxPlugins is not supported by this native addon')
      }
      const extraDirs = Array.isArray(msg.extraDirs) ? msg.extraDirs.map(String) : undefined
      const includeDefaults = typeof msg.includeDefaults === 'boolean' ? msg.includeDefaults : undefined
      const outOfProcess = typeof msg.outOfProcess === 'boolean' ? msg.outOfProcess : undefined
      const report = await addon.scanOfxPlugins(extraDirs, includeDefaults, outOfProcess)
      reply({ type: 'scanOfxPluginsResult', report })
      return true
    }
    case 'listOfxPlugins': {
      if (typeof addon.listOfxPlugins !== 'function') {
        throw new Error('listOfxPlugins is not supported by this native addon')
      }
      reply({ type: 'listOfxPluginsResult', plugins: addon.listOfxPlugins() })
      return true
    }
    case 'getOfxPluginParams': {
      if (typeof addon.getOfxPluginParams !== 'function') {
        throw new Error('getOfxPluginParams is not supported by this native addon')
      }
      const params = addon.getOfxPluginParams(
        String(msg.pluginId ?? ''),
        typeof msg.bundlePath === 'string' ? msg.bundlePath : undefined,
      )
      reply({ type: 'getOfxPluginParamsResult', params })
      return true
    }
    case 'reloadOfxPlugin': {
      if (typeof addon.reloadOfxPlugin !== 'function') {
        throw new Error('reloadOfxPlugin is not supported by this native addon')
      }
      reply({ type: 'reloadOfxPluginResult', result: addon.reloadOfxPlugin(String(msg.instanceId ?? '')) })
      return true
    }
    case 'ofxCrashEvents': {
      if (typeof addon.ofxCrashEvents !== 'function') {
        throw new Error('ofxCrashEvents is not supported by this native addon')
      }
      const events = addon.ofxCrashEvents(typeof msg.drain === 'boolean' ? msg.drain : undefined)
      reply({ type: 'ofxCrashEventsResult', events })
      return true
    }
    case 'validateWasmPlugin': {
      if (typeof addon.validateWasmPlugin !== 'function') {
        throw new Error('validateWasmPlugin is not supported by this native addon')
      }
      const plugin = addon.validateWasmPlugin(
        String(msg.wasmPath ?? ''),
        typeof msg.register === 'boolean' ? msg.register : undefined,
        typeof msg.maxMemoryBytes === 'number' ? msg.maxMemoryBytes : undefined,
        typeof msg.maxFuelPerFrame === 'number' ? msg.maxFuelPerFrame : undefined,
      )
      reply({ type: 'validateWasmPluginResult', plugin })
      return true
    }
    case 'listWasmPlugins': {
      if (typeof addon.listWasmPlugins !== 'function') {
        throw new Error('listWasmPlugins is not supported by this native addon')
      }
      reply({ type: 'listWasmPluginsResult', plugins: addon.listWasmPlugins() })
      return true
    }
    case 'importAeBridgeJson': {
      if (typeof addon.importAeBridgeJson !== 'function') {
        throw new Error('importAeBridgeJson is not supported by this native addon')
      }
      const result = addon.importAeBridgeJson(
        String(msg.aeBridgeJson ?? ''),
        typeof msg.projectNameOverride === 'string' ? msg.projectNameOverride : undefined,
      )
      reply({ type: 'importAeBridgeJsonResult', result })
      return true
    }
    case 'interchangeExport': {
      if (typeof addon.interchangeExport !== 'function') {
        throw new Error('interchangeExport is not supported by this native addon')
      }
      const opts =
        msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
      const res = addon.interchangeExport(String(msg.projectJson ?? ''), String(msg.format ?? ''), opts)
      reply({
        type: 'interchangeExportResult',
        result: {
          format: res.format,
          bytes: new Uint8Array(res.bytes.buffer, res.bytes.byteOffset, res.bytes.byteLength),
          warnings: res.warnings,
        },
      })
      return true
    }
    case 'interchangeImport': {
      if (typeof addon.interchangeImport !== 'function') {
        throw new Error('interchangeImport is not supported by this native addon')
      }
      const opts =
        msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
      const bytesBuf = toBuffer(msg.bytes, 'bytes')
      const result = addon.interchangeImport(bytesBuf, String(msg.format ?? ''), opts)
      reply({ type: 'interchangeImportResult', result })
      return true
    }
    case 'interchangeExportFile': {
      if (typeof addon.interchangeExportFile !== 'function') {
        throw new Error('interchangeExportFile is not supported by this native addon')
      }
      const opts =
        msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
      const warnings = addon.interchangeExportFile(
        String(msg.projectJson ?? ''),
        String(msg.outPath ?? ''),
        typeof msg.format === 'string' ? msg.format : undefined,
        opts,
      )
      reply({ type: 'interchangeExportFileResult', warnings })
      return true
    }
    case 'interchangeImportFile': {
      if (typeof addon.interchangeImportFile !== 'function') {
        throw new Error('interchangeImportFile is not supported by this native addon')
      }
      const opts =
        msg.options && typeof msg.options === 'object' ? (msg.options as Record<string, unknown>) : undefined
      const result = addon.interchangeImportFile(
        String(msg.inPath ?? ''),
        typeof msg.format === 'string' ? msg.format : undefined,
        opts,
      )
      reply({ type: 'interchangeImportFileResult', result })
      return true
    }
    case 'syncMulticamAudio': {
      if (typeof addon.syncMulticamAudio !== 'function') {
        throw new Error('syncMulticamAudio is not supported by this native addon')
      }
      const resultJson = await addon.syncMulticamAudio(String(msg.requestJson ?? ''))
      reply({ type: 'syncMulticamAudioResult', result: JSON.parse(resultJson) })
      return true
    }
    case 'syncMulticamTimecode': {
      if (typeof addon.syncMulticamTimecode !== 'function') {
        throw new Error('syncMulticamTimecode is not supported by this native addon')
      }
      const resultJson = addon.syncMulticamTimecode(String(msg.requestJson ?? ''))
      reply({ type: 'syncMulticamTimecodeResult', result: JSON.parse(resultJson) })
      return true
    }
    case 'multicamGridHitTest': {
      if (typeof addon.multicamGridHitTest !== 'function') {
        throw new Error('multicamGridHitTest is not supported by this native addon')
      }
      const angle = addon.multicamGridHitTest(
        String(msg.layout ?? ''),
        Number(msg.nx ?? 0),
        Number(msg.ny ?? 0),
      )
      reply({ type: 'multicamGridHitTestResult', angle: typeof angle === 'number' ? angle : null })
      return true
    }
    case 'trackPoint': {
      if (typeof addon.trackPoint !== 'function') {
        throw new Error('trackPoint is not supported by this native addon')
      }
      const curveJson = await addon.trackPoint(String(msg.requestJson ?? ''))
      reply({ type: 'trackPointResult', curve: JSON.parse(curveJson) })
      return true
    }
    case 'trackPlanar': {
      if (typeof addon.trackPlanar !== 'function') {
        throw new Error('trackPlanar is not supported by this native addon')
      }
      const curveJson = await addon.trackPlanar(String(msg.requestJson ?? ''))
      reply({ type: 'trackPlanarResult', curve: JSON.parse(curveJson) })
      return true
    }
    case 'trackMask': {
      if (typeof addon.trackMask !== 'function') {
        throw new Error('trackMask is not supported by this native addon')
      }
      const curveJson = await addon.trackMask(String(msg.requestJson ?? ''))
      reply({ type: 'trackMaskResult', curve: JSON.parse(curveJson) })
      return true
    }
    case 'solveCameraTrack': {
      if (typeof addon.solveCameraTrack !== 'function') {
        throw new Error('solveCameraTrack is not supported by this native addon')
      }
      const solveJson = await addon.solveCameraTrack(String(msg.requestJson ?? ''))
      reply({ type: 'solveCameraTrackResult', result: JSON.parse(solveJson) })
      return true
    }
    case 'computeGroundPlane': {
      if (typeof addon.computeGroundPlane !== 'function') {
        throw new Error('computeGroundPlane is not supported by this native addon')
      }
      const fitJson = addon.computeGroundPlane(String(msg.requestJson ?? ''))
      reply({ type: 'computeGroundPlaneResult', result: JSON.parse(fitJson) })
      return true
    }
    case 'rotoModelStatus': {
      if (typeof addon.rotoModelStatus !== 'function') {
        throw new Error('rotoModelStatus is not supported by this native addon')
      }
      reply({ type: 'rotoModelStatusResult', status: addon.rotoModelStatus(String(msg.modelsRoot ?? '')) })
      return true
    }
    case 'rotoInstallModelPart': {
      if (typeof addon.rotoInstallModelPart !== 'function') {
        throw new Error('rotoInstallModelPart is not supported by this native addon')
      }
      addon.rotoInstallModelPart(String(msg.modelsRoot ?? ''), String(msg.fileName ?? ''))
      reply({ type: 'rotoInstallModelPartResult' })
      return true
    }
    case 'rotoRemoveModel': {
      if (typeof addon.rotoRemoveModel !== 'function') {
        throw new Error('rotoRemoveModel is not supported by this native addon')
      }
      const removed = addon.rotoRemoveModel(String(msg.modelsRoot ?? ''))
      reply({ type: 'rotoRemoveModelResult', removed })
      return true
    }
    case 'rotoPromptHash': {
      if (typeof addon.rotoPromptHash !== 'function') {
        throw new Error('rotoPromptHash is not supported by this native addon')
      }
      reply({ type: 'rotoPromptHashResult', hash: addon.rotoPromptHash(String(msg.promptsJson ?? '')) })
      return true
    }
    case 'rotoCapabilities': {
      if (typeof addon.rotoCapabilities !== 'function') {
        throw new Error('rotoCapabilities is not supported by this native addon')
      }
      reply({ type: 'rotoCapabilitiesResult', capabilities: addon.rotoCapabilities() })
      return true
    }
    default:
      return false
  }
}
