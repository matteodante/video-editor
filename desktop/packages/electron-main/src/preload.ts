/**
 * ElectronHostBridge, the preload half: implements `HostBridge` with Electron's IPC and `sharedTexture`, and exposes
 * it to the page as `window.editorHost` (contextIsolation on, no Node in the page). The page's root hands it to the
 * UI; nothing in `@editor/ui` imports Electron (plan 5.4, checked by `scripts/check-boundaries.mjs`).
 */
import { contextBridge, ipcRenderer, sharedTexture, webUtils } from 'electron'
import type {
  AiModelCacheEntry,
  AiTranscriptionOptions,
  AiTranscriptionProgress,
  AiTranscriptionResult,
  AtomicWriteOptions,
  AudioTelemetry,
  CloudAuthRequestOptions,
  CloudAuthResponse,
  CloudAuthStatus,
  DesktopMicrophoneAccess,
  EngineFrame,
  ExportCapabilities,
  ExportJobRequest,
  ExportProgress,
  HostBridge,
  MediaFilmstripTile,
  MediaProbeResult,
  MediaProxyResult,
  MediaWaveformResult,
  NativeFileInfo,
  NativeSaveFileFilter,
  PlayOptions,
  RamCacheStatus,
  ScopeConfigureOptions,
  ScopeEngineFrame,
  SmoothingMethodSpec,
  StabilizationProbeResult,
  StreamInfo,
  WorkspaceDirEntry,
  WorkspaceEntryStat,
  WorkspaceState,
} from '@editor/host-bridge'
import {
  AI_MODELS_DELETE_CHANNEL,
  AI_MODELS_DIR_CHANNEL,
  AI_MODELS_LIST_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
  AUDIO_REQUEST_MICROPHONE_CHANNEL,
  AUDIO_SET_MONITOR_CHANNEL,
  AUDIO_TELEMETRY_CHANNEL,
  CLOUD_AUTH_REQUEST_CHANNEL,
  CLOUD_AUTH_SET_TOKEN_CHANNEL,
  CLOUD_AUTH_SIGN_OUT_CHANNEL,
  CLOUD_AUTH_STATUS_CHANNEL,
  type AudioMonitorCommand,
  DOCUMENT_PATCH_CHANNEL,
  DOCUMENT_SNAPSHOT_CHANNEL,
  ENGINE_CACHE_STATUS_CHANNEL,
  ENGINE_CACHE_STATUS_EVENT_CHANNEL,
  ENGINE_CLEAR_RAM_CACHE_CHANNEL,
  ENGINE_CLOSE_CHANNEL,
  ENGINE_OPEN_CHANNEL,
  ENGINE_RAM_PREVIEW_CHANNEL,
  ENGINE_START_AUDIO_CHANNEL,
  EXPORT_CANCEL_CHANNEL,
  EXPORT_CAPABILITIES_CHANNEL,
  EXPORT_PROGRESS_CHANNEL,
  EXPORT_START_CHANNEL,
  FILES_MEDIA_URL_CHANNEL,
  FILES_PICK_DIR_CHANNEL,
  FILES_PICK_MEDIA_CHANNEL,
  FILES_PICK_SAVE_CHANNEL,
  FILES_SCAN_FOLDER_CHANNEL,
  FILES_STAT_PATHS_CHANNEL,
  FRAMES_INFO_CHANNEL,
  LIVE_LOG_CHANNEL,
  MEDIA_FILMSTRIP_CHANNEL,
  MEDIA_PROBE_CHANNEL,
  MEDIA_PROXY_CANCEL_CHANNEL,
  MEDIA_PROXY_DELETE_CHANNEL,
  MEDIA_PROXY_GENERATE_CHANNEL,
  MEDIA_PROXY_HAS_CHANNEL,
  MEDIA_PROXY_PROGRESS_CHANNEL,
  MEDIA_PROXY_SET_PREVIEW_CHANNEL,
  MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
  MEDIA_THUMBNAIL_CHANNEL,
  MEDIA_WAVEFORM_CHANNEL,
  PLAY_CHANNEL,
  SCOPES_CONFIGURE_CHANNEL,
  SEEK_CHANNEL,
  SHELL_OPEN_EXTERNAL_CHANNEL,
  STABILIZATION_METHODS_CHANNEL,
  STABILIZATION_PROBE_CHANNEL,
  STOP_CHANNEL,
  WORKSPACE_CHOOSE_DIR_CHANNEL,
  WORKSPACE_ENSURE_DIR_CHANNEL,
  WORKSPACE_FORGET_DIR_CHANNEL,
  WORKSPACE_GET_STATE_CHANNEL,
  WORKSPACE_LIST_CHANNEL,
  WORKSPACE_READ_BYTES_CHANNEL,
  WORKSPACE_READ_TEXT_CHANNEL,
  WORKSPACE_REMOVE_CHANNEL,
  WORKSPACE_RESOLVE_PATH_CHANNEL,
  WORKSPACE_SELECT_DIR_CHANNEL,
  WORKSPACE_STAT_CHANNEL,
  WORKSPACE_WRITE_BYTES_CHANNEL,
  WORKSPACE_WRITE_TEXT_CHANNEL,
  type DocumentCommand,
  type EngineOpenRequest,
  type LiveLogEventPayload,
  type PlaybackCommand,
} from './channels'

export interface ExposeHostBridgeOptions {
  /** Optional diagnostics hooks (used by automated gates; omitted in normal app runs). */
  diagnostics?: {
    record(kind: string, value: unknown): void
    log(line: string): void
  }
}

export function exposeHostBridge(options: ExposeHostBridgeOptions = {}): HostBridge {
  const subscribers = new Set<(frame: EngineFrame) => void>()
  const scopeSubscribers = new Set<(frame: ScopeEngineFrame) => void>()
  const cacheStatusSubscribers = new Set<(status: RamCacheStatus) => void>()
  ipcRenderer.on(ENGINE_CACHE_STATUS_EVENT_CHANNEL, (_e, status: RamCacheStatus) => {
    if (!status) return
    for (const cb of cacheStatusSubscribers) cb(status)
  })
  const proxyProgressSubscribers = new Map<string, Set<(progress: number) => void>>()
  ipcRenderer.on(MEDIA_PROXY_PROGRESS_CHANNEL, (_e, payload: { mediaId?: unknown; progress?: unknown }) => {
    const mediaId = String(payload?.mediaId ?? '')
    const progress = Number(payload?.progress ?? 0)
    const listeners = proxyProgressSubscribers.get(mediaId)
    if (!listeners) return
    for (const cb of listeners) cb(progress)
  })
  const aiProgressSubscribers = new Map<string, Set<(progress: AiTranscriptionProgress) => void>>()
  ipcRenderer.on(
    AI_TRANSCRIBE_PROGRESS_CHANNEL,
    (_e, payload: { jobId?: unknown; progress?: AiTranscriptionProgress }) => {
      const jobId = String(payload?.jobId ?? '')
      if (!payload?.progress) return
      const listeners = aiProgressSubscribers.get(jobId)
      if (!listeners) return
      for (const cb of listeners) cb(payload.progress)
    },
  )
  const emitLiveLog = (
    source: LiveLogEventPayload['source'],
    event: string,
    data?: Record<string, unknown>,
    level: LiveLogEventPayload['level'] = 'info',
  ) => {
    try {
      ipcRenderer.send(LIVE_LOG_CHANNEL, { source, event, level, data } satisfies LiveLogEventPayload)
    } catch {}
  }

  // The page numbers its transport requests, so it knows a request's number the moment it sends it: a frame made for
  // an older request than the latest is dropped here, never opened (its texture goes back to the engine at once).
  let latest = 0
  let staleDropCount = 0
  let lastStaleDropWarnAt = 0
  let lastNoSubscriberWarnAt = 0
  const send = (channel: string, frame: number, options: PlayOptions = {}) => {
    latest += 1
    const command: PlaybackCommand = { request: latest, frame, ...options }
    ipcRenderer.send(channel, command)
    emitLiveLog('preload', 'transport', { channel, frame, request: latest, ...options })
  }
  // Each shared texture the main process sends is one engine frame; the picture it opens keeps the texture alive after
  // `imported.release()`, and Electron reports `allReferencesReleased` to the main process once that picture is closed.
  sharedTexture.setSharedTextureReceiver(async ({ importedSharedTexture: imported }, options) => {
    try {
      const tags = (options ?? {}) as {
        stream?: unknown
        mode?: unknown
        n?: unknown
        tick?: unknown
        revision?: unknown
        request?: unknown
        fromCache?: unknown
      }
      if (tags.stream === 'scopes') {
        const scopeFrame: ScopeEngineFrame = {
          mode: String(tags.mode ?? 'parade'),
          open: () => imported.getVideoFrame(),
        }
        for (const subscriber of scopeSubscribers) subscriber(scopeFrame)
        return
      }
      const n = Number(tags.n)
      const tick = Number(tags.tick ?? 0)
      const revision = Number(tags.revision ?? 0)
      const request = Number(tags.request)
      if (request < latest) {
        staleDropCount += 1
        const nowMs = performance.now()
        if (nowMs - lastStaleDropWarnAt >= 500) {
          lastStaleDropWarnAt = nowMs
          const count = staleDropCount
          staleDropCount = 0
          emitLiveLog('preload', 'preload.stale_frame_drop', { count, lastN: n, frameReq: request, latest })
        }
        return
      }
      if (subscribers.size === 0) {
        const nowMs = performance.now()
        if (nowMs - lastNoSubscriberWarnAt >= 1000) {
          lastNoSubscriberWarnAt = nowMs
          emitLiveLog('preload', 'preload.no_subscriber', { n, request }, 'warn')
        }
        return
      }
      const frame: EngineFrame = {
        n,
        tick,
        revision,
        request,
        fromCache: Boolean(tags.fromCache),
        open: () => imported.getVideoFrame(),
      }
      for (const subscriber of subscribers) subscriber(frame)
    } finally {
      imported.release()
    }
  })
  const bridge: HostBridge = {
    frames: {
      info: () => ipcRenderer.invoke(FRAMES_INFO_CHANNEL) as Promise<StreamInfo>,
      subscribe(onFrame) {
        subscribers.add(onFrame)
        return () => {
          subscribers.delete(onFrame)
        }
      },
    },
    playback: {
      play: (from, options) => send(PLAY_CHANNEL, from, options),
      stop: () => send(STOP_CHANNEL, 0),
      seek: (frame) => send(SEEK_CHANNEL, frame),
    },
    document: {
      snapshot: (text, revision, media) => ipcRenderer.send(DOCUMENT_SNAPSHOT_CHANNEL, { text, revision, media } satisfies DocumentCommand),
      patch: (text, revision, media) => ipcRenderer.send(DOCUMENT_PATCH_CHANNEL, { text, revision, media } satisfies DocumentCommand),
    },
    engine: {
      open: (text, revision, width, height, devicePixelRatio, quality = 1, media) =>
        ipcRenderer.invoke(ENGINE_OPEN_CHANNEL, {
          text,
          revision,
          width,
          height,
          devicePixelRatio,
          quality,
          media,
        } satisfies EngineOpenRequest) as Promise<StreamInfo & { generation: number }>,
      startAudio: (request: number, fromFrame?: number) =>
        ipcRenderer.invoke(ENGINE_START_AUDIO_CHANNEL, request, fromFrame) as Promise<void>,
      ramPreview: (from: number, end?: number, request?: number) => {
        latest += 1
        const req = request ?? latest
        latest = Math.max(latest, req)
        emitLiveLog('preload', 'transport.ramPreview', { from, end, request: req })
        return ipcRenderer.invoke(ENGINE_RAM_PREVIEW_CHANNEL, from, end, req) as Promise<number>
      },
      getCacheStatus: () => ipcRenderer.invoke(ENGINE_CACHE_STATUS_CHANNEL) as Promise<RamCacheStatus>,
      clearRamCache: () => ipcRenderer.invoke(ENGINE_CLEAR_RAM_CACHE_CHANNEL) as Promise<void>,
      close: () => ipcRenderer.invoke(ENGINE_CLOSE_CHANNEL) as Promise<void>,
      onCacheStatus: (listener: (status: RamCacheStatus) => void) => {
        cacheStatusSubscribers.add(listener)
        return () => {
          cacheStatusSubscribers.delete(listener)
        }
      },
    },
    scopes: {
      configure: (cfg: ScopeConfigureOptions) => ipcRenderer.send(SCOPES_CONFIGURE_CHANNEL, cfg),
      subscribe(onFrame) {
        scopeSubscribers.add(onFrame)
        return () => {
          scopeSubscribers.delete(onFrame)
        }
      },
    },
    workspace: {
      getState: () => ipcRenderer.invoke(WORKSPACE_GET_STATE_CHANNEL) as Promise<WorkspaceState>,
      chooseDirectory: () =>
        ipcRenderer.invoke(WORKSPACE_CHOOSE_DIR_CHANNEL) as Promise<WorkspaceState>,
      selectDirectory: (dirPath: string) =>
        ipcRenderer.invoke(WORKSPACE_SELECT_DIR_CHANNEL, dirPath) as Promise<WorkspaceState>,
      forgetDirectory: (dirPath: string) =>
        ipcRenderer.invoke(WORKSPACE_FORGET_DIR_CHANNEL, dirPath) as Promise<WorkspaceState>,
      readBytes: async (relPath: string) => {
        const res = (await ipcRenderer.invoke(WORKSPACE_READ_BYTES_CHANNEL, relPath)) as Uint8Array
        return res instanceof Uint8Array ? res : new Uint8Array(res)
      },
      readText: (relPath: string, opts?: { readonly backupDir?: string }) =>
        ipcRenderer.invoke(WORKSPACE_READ_TEXT_CHANNEL, relPath, opts) as Promise<string>,
      writeBytes: (relPath: string, data: Uint8Array, opts?: AtomicWriteOptions) =>
        ipcRenderer.invoke(WORKSPACE_WRITE_BYTES_CHANNEL, relPath, data, opts) as Promise<void>,
      writeText: (relPath: string, text: string, opts?: AtomicWriteOptions) =>
        ipcRenderer.invoke(WORKSPACE_WRITE_TEXT_CHANNEL, relPath, text, opts) as Promise<void>,
      stat: (relPath: string) =>
        ipcRenderer.invoke(WORKSPACE_STAT_CHANNEL, relPath) as Promise<WorkspaceEntryStat>,
      list: (relPath: string) =>
        ipcRenderer.invoke(WORKSPACE_LIST_CHANNEL, relPath) as Promise<readonly WorkspaceDirEntry[]>,
      ensureDir: (relPath: string) =>
        ipcRenderer.invoke(WORKSPACE_ENSURE_DIR_CHANNEL, relPath) as Promise<void>,
      remove: (relPath: string, opts?: { readonly recursive?: boolean }) =>
        ipcRenderer.invoke(WORKSPACE_REMOVE_CHANNEL, relPath, opts) as Promise<void>,
      resolvePath: (relPath: string) =>
        ipcRenderer.invoke(WORKSPACE_RESOLVE_PATH_CHANNEL, relPath) as Promise<string>,
    },
    files: {
      pickMediaFiles: (opts?: { readonly multiple?: boolean }) =>
        ipcRenderer.invoke(FILES_PICK_MEDIA_CHANNEL, opts) as Promise<readonly NativeFileInfo[]>,
      pickDirectory: () => ipcRenderer.invoke(FILES_PICK_DIR_CHANNEL) as Promise<string | null>,
      pickSavePath: (opts?: {
        readonly defaultPath?: string
        readonly filters?: readonly NativeSaveFileFilter[]
      }) => ipcRenderer.invoke(FILES_PICK_SAVE_CHANNEL, opts) as Promise<string | null>,
      statPaths: (paths: readonly string[]) =>
        ipcRenderer.invoke(FILES_STAT_PATHS_CHANNEL, paths) as Promise<
          Record<string, NativeFileInfo | null>
        >,
      scanFolderForMedia: (dirPath: string, fileNames: readonly string[]) =>
        ipcRenderer.invoke(FILES_SCAN_FOLDER_CHANNEL, dirPath, fileNames) as Promise<
          Record<string, NativeFileInfo>
        >,
      mediaUrl: (absPath: string) =>
        ipcRenderer.invoke(FILES_MEDIA_URL_CHANNEL, absPath) as Promise<string>,
      getPathForFile: (file: File) => {
        try {
          return webUtils.getPathForFile(file)
        } catch {
          return ''
        }
      },
    },
    media: {
      probe: (absPath: string) =>
        ipcRenderer.invoke(MEDIA_PROBE_CHANNEL, absPath) as Promise<MediaProbeResult>,
      extractThumbnail: (mediaId: string, absPath: string, atSeconds: number, width?: number, height?: number) =>
        ipcRenderer.invoke(MEDIA_THUMBNAIL_CHANNEL, mediaId, absPath, atSeconds, width, height) as Promise<string>,
      extractFilmstrip: (
        mediaId: string,
        absPath: string,
        timestamps: readonly number[],
        tileWidth?: number,
        tileHeight?: number,
      ) =>
        ipcRenderer.invoke(MEDIA_FILMSTRIP_CHANNEL, mediaId, absPath, timestamps, tileWidth, tileHeight) as Promise<
          readonly MediaFilmstripTile[]
        >,
      generateProxy: async (mediaId: string, sourcePath: string, onProgress?: (progress: number) => void) => {
        let listeners: Set<(progress: number) => void> | undefined
        if (onProgress) {
          listeners = proxyProgressSubscribers.get(mediaId) ?? new Set()
          listeners.add(onProgress)
          proxyProgressSubscribers.set(mediaId, listeners)
        }
        try {
          return (await ipcRenderer.invoke(
            MEDIA_PROXY_GENERATE_CHANNEL,
            mediaId,
            sourcePath,
          )) as MediaProxyResult
        } finally {
          if (onProgress && listeners) {
            listeners.delete(onProgress)
            if (listeners.size === 0) proxyProgressSubscribers.delete(mediaId)
          }
        }
      },
      cancelProxy: (mediaId: string) =>
        ipcRenderer.invoke(MEDIA_PROXY_CANCEL_CHANNEL, mediaId) as Promise<void>,
      hasProxy: (mediaId: string) =>
        ipcRenderer.invoke(MEDIA_PROXY_HAS_CHANNEL, mediaId) as Promise<string | null>,
      deleteProxy: (mediaId: string) =>
        ipcRenderer.invoke(MEDIA_PROXY_DELETE_CHANNEL, mediaId) as Promise<void>,
      setPreviewProxies: (proxies: Record<string, string>) =>
        ipcRenderer.invoke(MEDIA_PROXY_SET_PREVIEW_CHANNEL, proxies) as Promise<void>,
      extractWaveform: (absPath: string, samplesPerSecond?: number) =>
        ipcRenderer.invoke(MEDIA_WAVEFORM_CHANNEL, absPath, samplesPerSecond) as Promise<MediaWaveformResult>,
      renderProjectFrame: (projectJson: string, frame: number, mediaFiles?: Record<string, string>) =>
        ipcRenderer.invoke(
          MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
          projectJson,
          frame,
          mediaFiles,
        ) as Promise<string>,
    },
    audio: {
      setMonitor: (volume: number, muted: boolean) =>
        ipcRenderer.send(AUDIO_SET_MONITOR_CHANNEL, { volume, muted } satisfies AudioMonitorCommand),
      telemetry: () => ipcRenderer.invoke(AUDIO_TELEMETRY_CHANNEL) as Promise<AudioTelemetry>,
      requestMicrophone: () =>
        ipcRenderer.invoke(AUDIO_REQUEST_MICROPHONE_CHANNEL) as Promise<DesktopMicrophoneAccess>,
    },
    export: {
      capabilities: () =>
        ipcRenderer.invoke(EXPORT_CAPABILITIES_CHANNEL) as Promise<ExportCapabilities>,
      start: (req: ExportJobRequest) =>
        ipcRenderer.invoke(EXPORT_START_CHANNEL, req) as Promise<string>,
      progress: (jobId: string) =>
        ipcRenderer.invoke(EXPORT_PROGRESS_CHANNEL, jobId) as Promise<ExportProgress>,
      cancel: (jobId: string) =>
        ipcRenderer.invoke(EXPORT_CANCEL_CHANNEL, jobId) as Promise<boolean>,
    },
    stabilization: {
      methods: () =>
        ipcRenderer.invoke(STABILIZATION_METHODS_CHANNEL) as Promise<readonly SmoothingMethodSpec[]>,
      probe: (absPath: string) =>
        ipcRenderer.invoke(STABILIZATION_PROBE_CHANNEL, absPath) as Promise<StabilizationProbeResult>,
    },
    shell: {
      openExternal: (url: string) =>
        ipcRenderer.invoke(SHELL_OPEN_EXTERNAL_CHANNEL, url) as Promise<void>,
    },
    cloudAuth: {
      status: () => ipcRenderer.invoke(CLOUD_AUTH_STATUS_CHANNEL) as Promise<CloudAuthStatus>,
      request: (url: string, init?: CloudAuthRequestOptions) =>
        ipcRenderer.invoke(CLOUD_AUTH_REQUEST_CHANNEL, url, init) as Promise<CloudAuthResponse>,
      setToken: (token: string, email?: string) =>
        ipcRenderer.invoke(CLOUD_AUTH_SET_TOKEN_CHANNEL, token, email) as Promise<void>,
      signOut: () => ipcRenderer.invoke(CLOUD_AUTH_SIGN_OUT_CHANNEL) as Promise<void>,
    },
    ai: {
      transcribe: async (
        jobId: string,
        absPath: string,
        aiOptions?: AiTranscriptionOptions,
        onProgress?: (progress: AiTranscriptionProgress) => void,
      ) => {
        let listeners: Set<(progress: AiTranscriptionProgress) => void> | undefined
        if (onProgress) {
          listeners = aiProgressSubscribers.get(jobId) ?? new Set()
          listeners.add(onProgress)
          aiProgressSubscribers.set(jobId, listeners)
        }
        try {
          return (await ipcRenderer.invoke(
            AI_TRANSCRIBE_CHANNEL,
            jobId,
            absPath,
            aiOptions,
          )) as AiTranscriptionResult
        } finally {
          if (onProgress && listeners) {
            listeners.delete(onProgress)
            if (listeners.size === 0) aiProgressSubscribers.delete(jobId)
          }
        }
      },
      cancelTranscription: (jobId: string) =>
        ipcRenderer.invoke(AI_TRANSCRIBE_CANCEL_CHANNEL, jobId) as Promise<void>,
      models: {
        dir: () => ipcRenderer.invoke(AI_MODELS_DIR_CHANNEL) as Promise<string>,
        list: () => ipcRenderer.invoke(AI_MODELS_LIST_CHANNEL) as Promise<readonly AiModelCacheEntry[]>,
        delete: (id: string) => ipcRenderer.invoke(AI_MODELS_DELETE_CHANNEL, id) as Promise<boolean>,
      },
    },
    diagnostics: {
      record(kind, value) {
        options.diagnostics?.record(kind, value)
      },
      log(line) {
        emitLiveLog('renderer', 'log', { line })
        options.diagnostics?.log(line)
      },
      emit(source, event, data, level) {
        emitLiveLog(source, event, data, level)
      },
    },
  }
  contextBridge.exposeInMainWorld('editorHost', bridge)
  return bridge
}
