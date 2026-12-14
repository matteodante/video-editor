import { contextBridge, ipcRenderer, sharedTexture, webUtils } from 'electron'
import {
  classifySessionError,
  isRevisionConflictError,
  isViewportKey,
  type AeBridgeImportResult,
  type AtomicWriteOptions,
  type CheckedProjectWriteOptions,
  type AudioPluginDescriptor,
  type AudioPluginProbeOptions,
  type AudioPluginScanOptions,
  type AudioPluginScanReport,
  type AudioPluginWindowOpenRequest,
  type AudioPluginWindowState,
  type AudioTelemetry,
  type CameraSolveResult,
  type CameraViewOptions,
  type CloudAuthRequestOptions,
  type CloudAuthResponse,
  type CloudAuthStatus,
  type ColorConfigDescription,
  type ComputeGroundPlaneRequest,
  type DesktopMicrophoneAccess,
  type EditorCommand,
  type EngineFrame,
  type EvaluatedItemAtFrame,
  type ExportCapabilities,
  type ExpressionDiagnostic,
  type ExpressionReport,
  type ExportJobRequest,
  type ExportProgress,
  type GroundPlaneAlignment,
  type GroundPlaneFit,
  type HostBridge,
  type InterchangeExportResult,
  type InterchangeFormatName,
  type InterchangeImportResult,
  type InterchangeOptionsInfo,
  type InterchangeWarningInfo,
  type JournalStatus,
  type MaskTrackCurve,
  type MediaFilmstripTile,
  type MediaViewerInfo,
  type MediaViewerKey,
  type MediaViewerTelemetry,
  type MediaProbeResult,
  type MediaProxyResult,
  type MediaWaveformResult,
  type MemoryReservation,
  type ModelDownloadProgress,
  type MulticamGridLayoutName,
  type MulticamSyncResult,
  type MulticamViewSpec,
  type NativeFileInfo,
  type NativeRenderQueueJob,
  type NativeRenderQueueJobSpec,
  type NativeRenderQueueSnapshot,
  type NativeSaveFileFilter,
  type NativeTranscript,
  type OfxCrashEventInfo,
  type OfxParamDescriptorInfo,
  type OfxPluginDescriptorInfo,
  type OfxReloadResult,
  type OfxScanOptions,
  type OfxScanReportInfo,
  type PdcPlan,
  type PdcStripInput,
  type PlanarTrackCurve,
  type PointTrackCurve,
  type ProjectCollectRequest,
  type ProjectCollectSummary,
  type RamCacheStatus,
  type RotoCapabilities,
  type RotoModelStatus,
  type ScopeConfigureOptions,
  type SecondMonitorOpenOptions,
  type SecondMonitorState,
  type ShotColorMatchResult,
  type SolveCameraTrackRequest,
  type SourceSpan,
  type ScopeEngineFrame,
  type SessionDelta,
  type SessionRecoveredEvent,
  type SessionSnapshot,
  type SmoothingMethodSpec,
  type StabilizationProbeResult,
  type StreamInfo,
  type SubtitleCue,
  type SubtitleFileFormat,
  type SyncMulticamAudioRequest,
  type SyncMulticamTimecodeRequest,
  type TrackMaskRequest,
  type TrackPlanarRequest,
  type TrackPointRequest,
  type TranscribeProgress,
  type TranscribeRequest,
  type TranscriptionModel,
  type TransmitDisplayInfo,
  type TwoPointTrackCurve,
  type ViewportAttachment,
  type ViewportFrame,
  type ViewportKey,
  type WasmPluginDescriptorInfo,
  type WasmValidateOptions,
  type WorkspaceDirEntry,
  type WorkspaceEntryStat,
  type WorkspaceProjectChangeEvent,
  type WorkspaceState,
  type WriteBinaryFileResult,
} from '@editor/host-bridge'
import { PLUGIN_WINDOW_CHANNELS } from './plugin-windows'
import {
  AI_CANCEL_MODEL_DOWNLOAD_CHANNEL,
  AI_DOWNLOAD_MODEL_CHANNEL,
  AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL,
  AI_MODELS_CHANNEL,
  AI_REMOVE_MODEL_CHANNEL,
  AI_PAUSES_CHANNEL,
  AI_RESERVATION_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
  AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL,
  AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL,
  AUDIO_PLUGINS_PROBE_CHANNEL,
  AUDIO_PLUGINS_SCAN_CHANNEL,
  AUDIO_RELEASE_MIXER_LIVE_CHANNEL,
  AUDIO_REQUEST_MICROPHONE_CHANNEL,
  AUDIO_SET_MIXER_LIVE_CHANNEL,
  AUDIO_SET_MONITOR_CHANNEL,
  AUDIO_TELEMETRY_CHANNEL,
  CLOUD_AUTH_REQUEST_CHANNEL,
  CLOUD_AUTH_SET_TOKEN_CHANNEL,
  CLOUD_AUTH_SIGN_OUT_CHANNEL,
  CLOUD_AUTH_STATUS_CHANNEL,
  CAPTIONS_FOR_TIMELINE_CHANNEL,
  CAPTIONS_OPEN_FILE_CHANNEL,
  CAPTIONS_SAVE_FILE_CHANNEL,
  CAPTIONS_WRITE_BESIDE_CHANNEL,
  PROJECT_COLLECT_CHANNEL,
  SECOND_MONITOR_CLOSE_CHANNEL,
  SECOND_MONITOR_GET_STATE_CHANNEL,
  SECOND_MONITOR_LIST_DISPLAYS_CHANNEL,
  SECOND_MONITOR_OPEN_CHANNEL,
  SECOND_MONITOR_STATE_EVENT_CHANNEL,
  SECOND_MONITOR_TOGGLE_CHANNEL,
  type AudioMonitorCommand,
  type KeyedProgressEvent,
  type MixerLiveCommand,
  DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL,
  DOCUMENT_PATCH_CHANNEL,
  DOCUMENT_SNAPSHOT_CHANNEL,
  ENGINE_CACHE_STATUS_CHANNEL,
  ENGINE_CACHE_STATUS_EVENT_CHANNEL,
  ENGINE_CLEAR_RAM_CACHE_CHANNEL,
  ENGINE_CLOSE_CHANNEL,
  ENGINE_OPEN_CHANNEL,
  ENGINE_RAM_PREVIEW_CHANNEL,
  ENGINE_START_AUDIO_CHANNEL,
  COLOR_BUILTIN_CONFIGS_CHANNEL,
  COLOR_COMPUTE_SHOT_MATCH_CHANNEL,
  COLOR_DESCRIBE_CONFIG_CHANNEL,
  EXPORT_CANCEL_CHANNEL,
  EXPORT_CAPABILITIES_CHANNEL,
  EXPORT_PROGRESS_CHANNEL,
  EXPORT_START_CHANNEL,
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
  RENDER_QUEUE_SNAPSHOT_EVENT_CHANNEL,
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
  FILES_MEDIA_URL_CHANNEL,
  FILES_PICK_DIR_CHANNEL,
  FILES_PICK_MEDIA_CHANNEL,
  FILES_PICK_OPEN_CHANNEL,
  FILES_PICK_SAVE_CHANNEL,
  FILES_SCAN_FOLDER_CHANNEL,
  FILES_STAT_PATHS_CHANNEL,
  FILES_WRITE_BINARY_CHANNEL,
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
  PLAY_REVERSE_CHANNEL,
  PLAYBACK_SET_CAMERA_VIEW_CHANNEL,
  PLAYBACK_SET_MULTICAM_VIEW_CHANNEL,
  SCOPES_CONFIGURE_CHANNEL,
  SEEK_CHANNEL,
  SESSION_APPLY_COMMAND_CHANNEL,
  SESSION_CHECK_JOURNAL_CHANNEL,
  SESSION_CLOSE_CHANNEL,
  SESSION_DELTA_EVENT_CHANNEL,
  SESSION_DISCARD_JOURNAL_CHANNEL,
  SESSION_OPEN_WITH_JOURNAL_CHANNEL,
  SESSION_PROJECT_JSON_CHANNEL,
  SESSION_QUERY_EXPRESSION_CHANNEL,
  SESSION_RECOVERED_EVENT_CHANNEL,
  SESSION_RECOVER_JOURNAL_CHANNEL,
  SESSION_RECOVER_JOURNAL_SNAPSHOT_CHANNEL,
  SESSION_REDO_CHANNEL,
  SESSION_REVISION_CHANNEL,
  SESSION_SAVE_PROJECT_CHANNEL,
  SESSION_SET_ITEM_EXTENSION_OVERLAY_CHANNEL,
  SESSION_SNAPSHOT_CHANNEL,
  SESSION_UNDO_CHANNEL,
  SHELL_OPEN_EXTERNAL_CHANNEL,
  STABILIZATION_METHODS_CHANNEL,
  STABILIZATION_PROBE_CHANNEL,
  STOP_CHANNEL,
  VIEWPORT_ATTACH_CHANNEL,
  VIEWPORT_DETACH_CHANNEL,
  VIEWPORT_LIST_CHANNEL,
  WORKSPACE_CHOOSE_DIR_CHANNEL,
  WORKSPACE_ENSURE_DIR_CHANNEL,
  WORKSPACE_FORGET_DIR_CHANNEL,
  WORKSPACE_GET_STATE_CHANNEL,
  WORKSPACE_LIST_CHANNEL,
  WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
  WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL,
  WORKSPACE_READ_BYTES_CHANNEL,
  WORKSPACE_READ_TEXT_CHANNEL,
  WORKSPACE_REMOVE_CHANNEL,
  WORKSPACE_RESOLVE_PATH_CHANNEL,
  WORKSPACE_SELECT_DIR_CHANNEL,
  WORKSPACE_STAT_CHANNEL,
  WORKSPACE_UNWATCH_PROJECT_CHANNEL,
  WORKSPACE_WATCH_PROJECT_CHANNEL,
  WORKSPACE_WRITE_BYTES_CHANNEL,
  WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL,
  WORKSPACE_WRITE_TEXT_CHANNEL,
  isMediaViewerKey,
  VIEWER_CLOSE_CHANNEL,
  VIEWER_INFO_CHANNEL,
  VIEWER_OPEN_CHANNEL,
  VIEWER_PLAY_CHANNEL,
  VIEWER_PLAY_REVERSE_CHANNEL,
  VIEWER_SEEK_CHANNEL,
  VIEWER_SET_MONITOR_CHANNEL,
  VIEWER_START_AUDIO_CHANNEL,
  VIEWER_STOP_CHANNEL,
  VIEWER_TELEMETRY_CHANNEL,
  VIEWER_WARM_CHANNEL,
  type DocumentCommand,
  type EngineOpenRequest,
  type LiveLogEventPayload,
  type PlaybackCommand,
  type SessionApplyCommandRequest,
  type ViewportAttachRequest,
  type ViewerCommand,
  type ViewerMonitorCommand,
  type ViewerOpenRequest,
} from './channels'

export interface ExposeHostBridgeOptions {
  diagnostics?: {
    record(kind: string, value: unknown): void
    log(line: string): void
  }
}

/** Routes a channel's progress pushes to the callback of the request with the same key while that request runs. */
function keyedProgress<T>(channel: string) {
  const listeners = new Map<string, Set<(progress: T) => void>>()
  ipcRenderer.on(channel, (_e, event: KeyedProgressEvent<T>) => {
    for (const cb of listeners.get(String(event?.key)) ?? []) cb(event.progress)
  })
  return async <R>(key: string, onProgress: ((progress: T) => void) | undefined, run: () => Promise<R>): Promise<R> => {
    if (!onProgress) return run()
    const set = listeners.get(key) ?? new Set()
    set.add(onProgress)
    listeners.set(key, set)
    try {
      return await run()
    } finally {
      set.delete(onProgress)
      if (set.size === 0) listeners.delete(key)
    }
  }
}

export function exposeHostBridge(options: ExposeHostBridgeOptions = {}): HostBridge {
  const subscribers = new Set<(frame: EngineFrame) => void>()
  const viewportSubscribers = new Map<ViewportKey, Set<(frame: ViewportFrame) => void>>()
  const scopeSubscribers = new Set<(frame: ScopeEngineFrame) => void>()
  const cacheStatusSubscribers = new Set<(status: RamCacheStatus) => void>()
  const deltaSubscribers = new Set<(delta: SessionDelta) => void>()
  const recoveredSubscribers = new Set<(event: SessionRecoveredEvent) => void>()
  const secondMonitorSubscribers = new Set<(state: SecondMonitorState) => void>()
  const renderQueueSubscribers = new Set<(snapshot: NativeRenderQueueSnapshot) => void>()
  const pluginWindowClosedSubscribers = new Set<
    (info: { readonly stripId: string; readonly slotId: string }) => void
  >()
  ipcRenderer.on(ENGINE_CACHE_STATUS_EVENT_CHANNEL, (_e, status: RamCacheStatus) => {
    if (!status) return
    for (const cb of cacheStatusSubscribers) cb(status)
  })
  ipcRenderer.on(SESSION_DELTA_EVENT_CHANNEL, (_e, delta: SessionDelta) => {
    if (!delta) return
    for (const cb of deltaSubscribers) cb(delta)
  })
  ipcRenderer.on(SESSION_RECOVERED_EVENT_CHANNEL, (_e, event: SessionRecoveredEvent) => {
    if (!event) return
    for (const cb of recoveredSubscribers) cb(event)
  })
  ipcRenderer.on(SECOND_MONITOR_STATE_EVENT_CHANNEL, (_e, state: SecondMonitorState) => {
    if (!state) return
    for (const cb of secondMonitorSubscribers) cb(state)
  })
  ipcRenderer.on(RENDER_QUEUE_SNAPSHOT_EVENT_CHANNEL, (_e, snapshot: NativeRenderQueueSnapshot) => {
    if (!snapshot) return
    for (const cb of renderQueueSubscribers) cb(snapshot)
  })
  ipcRenderer.on(
    PLUGIN_WINDOW_CHANNELS.closedEvent,
    (_e, info: { readonly stripId: string; readonly slotId: string }) => {
      if (!info) return
      for (const cb of pluginWindowClosedSubscribers) cb(info)
    },
  )
  const proxyProgressSubscribers = new Map<string, Set<(progress: number) => void>>()
  ipcRenderer.on(MEDIA_PROXY_PROGRESS_CHANNEL, (_e, payload: { mediaId?: unknown; progress?: unknown }) => {
    const mediaId = String(payload?.mediaId ?? '')
    const progress = Number(payload?.progress ?? 0)
    const listeners = proxyProgressSubscribers.get(mediaId)
    if (!listeners) return
    for (const cb of listeners) cb(progress)
  })
  let projectWatchEpoch = 0
  let nextProjectWatchToken = 0
  const projectWatchSubscribers = new Map<string, Set<(event: WorkspaceProjectChangeEvent) => void>>()
  const activeProjectWatchTokens = new Map<string, number>()
  const resetProjectWatchCache = () => {
    projectWatchEpoch += 1
    projectWatchSubscribers.clear()
    activeProjectWatchTokens.clear()
  }
  ipcRenderer.on(WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL, () => {
    resetProjectWatchCache()
  })
  ipcRenderer.on(
    WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
    (_e, payload: WorkspaceProjectChangeEvent | undefined) => {
      if (!payload?.projectId) return
      const listeners = projectWatchSubscribers.get(payload.projectId)
      if (!listeners) return
      for (const cb of [...listeners]) cb(payload)
    },
  )
  const withTranscribeProgress = keyedProgress<TranscribeProgress>(AI_TRANSCRIBE_PROGRESS_CHANNEL)
  const withDownloadProgress = keyedProgress<ModelDownloadProgress>(AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL)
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

  let latest = 0
  let staleDropCount = 0
  let lastStaleDropWarnAt = 0
  let lastNoSubscriberWarnAt = 0
  const send = (channel: string, frame: number, options: Omit<PlaybackCommand, 'request' | 'frame'> = {}) => {
    latest += 1
    const command: PlaybackCommand = { request: latest, frame, ...options }
    ipcRenderer.send(channel, command)
    emitLiveLog('preload', 'transport', { channel, frame, request: latest, ...options })
  }
  // Media viewers number their own requests, one counter per key that only grows (a reopen keeps it), so a frame from
  // an earlier request or an earlier viewer on that key never shows. A warm takes a number but presents nothing, so it
  // does not raise the threshold: a seek's frame still in flight behind it stays visible.
  const viewerSubscribers = new Map<MediaViewerKey, Set<(frame: EngineFrame) => void>>()
  const viewerRequests = new Map<MediaViewerKey, { next: number; shown: number }>()
  let viewerStaleDrops = 0
  let lastViewerStaleWarnAt = 0
  const nextViewerRequest = (key: MediaViewerKey, presents: boolean) => {
    const counter = viewerRequests.get(key) ?? { next: 0, shown: 0 }
    counter.next += 1
    if (presents) counter.shown = counter.next
    viewerRequests.set(key, counter)
    return counter.next
  }
  const sendViewer = (channel: string, command: Omit<ViewerCommand, 'request'>, presents = true) => {
    ipcRenderer.send(channel, { ...command, request: nextViewerRequest(command.key, presents) } satisfies ViewerCommand)
  }
  // Each shared texture the main process sends is one engine frame; the picture it opens keeps the texture alive after
  // `imported.release()`, and Electron reports `allReferencesReleased` to the main process once that picture is closed.
  sharedTexture.setSharedTextureReceiver(async ({ importedSharedTexture: imported }, options) => {
    try {
      const tags = (options ?? {}) as {
        viewportKey?: unknown
        stream?: unknown
        mode?: unknown
        n?: unknown
        tick?: unknown
        revision?: unknown
        request?: unknown
        fromCache?: unknown
      }
      const rawViewport = String(tags.viewportKey ?? (tags.stream === 'scopes' ? 'scopes' : 'program'))
      if (tags.stream === 'viewer') {
        if (!isMediaViewerKey(rawViewport)) return
        const request = Number(tags.request)
        if (request < (viewerRequests.get(rawViewport)?.shown ?? 0)) {
          viewerStaleDrops += 1
          const nowMs = performance.now()
          if (nowMs - lastViewerStaleWarnAt >= 500) {
            lastViewerStaleWarnAt = nowMs
            emitLiveLog('preload', 'preload.viewer_stale_frame_drop', { viewportKey: rawViewport, count: viewerStaleDrops })
            viewerStaleDrops = 0
          }
          return
        }
        const listeners = viewerSubscribers.get(rawViewport)
        if (!listeners || listeners.size === 0) return
        const frame: EngineFrame = {
          viewportKey: rawViewport,
          n: Number(tags.n),
          tick: Number(tags.tick ?? 0),
          revision: Number(tags.revision ?? 0),
          request,
          fromCache: Boolean(tags.fromCache),
          open: () => imported.getVideoFrame(),
        }
        for (const subscriber of listeners) subscriber(frame)
        return
      }
      const viewportKey: ViewportKey = isViewportKey(rawViewport) ? rawViewport : 'program'
      if (tags.stream === 'scopes' || viewportKey === 'scopes') {
        const scopeFrame: ScopeEngineFrame = {
          mode: String(tags.mode ?? 'parade'),
          open: () => imported.getVideoFrame(),
        }
        for (const subscriber of scopeSubscribers) subscriber(scopeFrame)
        const scopedViewers = viewportSubscribers.get('scopes')
        if (scopedViewers && scopedViewers.size > 0) {
          const vpFrame: ViewportFrame = {
            viewportKey: 'scopes',
            n: 0,
            tick: 0,
            revision: 0,
            request: 0,
            open: () => imported.getVideoFrame(),
          }
          for (const subscriber of scopedViewers) subscriber(vpFrame)
        }
        return
      }
      const n = Number(tags.n)
      const tick = Number(tags.tick ?? 0)
      const revision = Number(tags.revision ?? 0)
      const request = Number(tags.request)
      if (viewportKey !== 'program') {
        const listeners = viewportSubscribers.get(viewportKey)
        if (!listeners || listeners.size === 0) return
        const vpFrame: ViewportFrame = {
          viewportKey,
          n,
          tick,
          revision,
          request,
          fromCache: Boolean(tags.fromCache),
          open: () => imported.getVideoFrame(),
        }
        for (const subscriber of listeners) subscriber(vpFrame)
        return
      }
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
      const programListeners = viewportSubscribers.get('program')
      if (subscribers.size === 0 && (!programListeners || programListeners.size === 0)) {
        const nowMs = performance.now()
        if (nowMs - lastNoSubscriberWarnAt >= 1000) {
          lastNoSubscriberWarnAt = nowMs
          emitLiveLog('preload', 'preload.no_subscriber', { n, request }, 'warn')
        }
        return
      }
      const frame: ViewportFrame = {
        viewportKey: 'program',
        n,
        tick,
        revision,
        request,
        fromCache: Boolean(tags.fromCache),
        open: () => imported.getVideoFrame(),
      }
      for (const subscriber of subscribers) subscriber(frame)
      if (programListeners) {
        for (const subscriber of programListeners) subscriber(frame)
      }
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
      subscribeViewport(viewportKey, onFrame) {
        const set = viewportSubscribers.get(viewportKey) ?? new Set()
        set.add(onFrame as (frame: ViewportFrame) => void)
        viewportSubscribers.set(viewportKey, set)
        return () => {
          set.delete(onFrame as (frame: ViewportFrame) => void)
          if (set.size === 0) viewportSubscribers.delete(viewportKey)
        }
      },
    },
    playback: {
      play: (from, options) => send(PLAY_CHANNEL, from, options),
      playReverse: (from, speed) => send(PLAY_REVERSE_CHANNEL, from, { speed }),
      stop: () => send(STOP_CHANNEL, 0),
      seek: (frame) => send(SEEK_CHANNEL, frame),
      setCameraView: (cameraOptions: CameraViewOptions | null) =>
        ipcRenderer.invoke(PLAYBACK_SET_CAMERA_VIEW_CHANNEL, cameraOptions) as Promise<void>,
      setMulticamView: (spec: MulticamViewSpec | null) =>
        ipcRenderer.invoke(PLAYBACK_SET_MULTICAM_VIEW_CHANNEL, spec) as Promise<void>,
    },
    document: {
      snapshot: (text, revision, media) => ipcRenderer.send(DOCUMENT_SNAPSHOT_CHANNEL, { text, revision, media } satisfies DocumentCommand),
      patch: (text, revision, media) => ipcRenderer.send(DOCUMENT_PATCH_CHANNEL, { text, revision, media } satisfies DocumentCommand),
      clearPreviewPatch: (compositionId?: string) => ipcRenderer.send(DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL, compositionId ?? null),
    },
    session: {
      applyCommand: (command: EditorCommand | string, baseRevision?: number, media?: Record<string, string>) => {
        const commandJson = typeof command === 'string' ? command : JSON.stringify(command)
        return (
          ipcRenderer.invoke(SESSION_APPLY_COMMAND_CHANNEL, {
            commandJson,
            baseRevision,
            media,
          } satisfies SessionApplyCommandRequest) as Promise<SessionDelta>
        ).catch((err) => {
          throw classifySessionError(err)
        })
      },
      undo: (compositionId?: string) =>
        (ipcRenderer.invoke(SESSION_UNDO_CHANNEL, compositionId) as Promise<SessionDelta>).catch((err) => {
          throw classifySessionError(err)
        }),
      redo: (compositionId?: string) =>
        (ipcRenderer.invoke(SESSION_REDO_CHANNEL, compositionId) as Promise<SessionDelta>).catch((err) => {
          throw classifySessionError(err)
        }),
      revision: () =>
        (ipcRenderer.invoke(SESSION_REVISION_CHANNEL) as Promise<number>).catch((err) => {
          throw classifySessionError(err)
        }),
      projectJson: () =>
        (ipcRenderer.invoke(SESSION_PROJECT_JSON_CHANNEL) as Promise<string>).catch((err) => {
          throw classifySessionError(err)
        }),
      snapshot: (compositionId?: string) =>
        (ipcRenderer.invoke(SESSION_SNAPSHOT_CHANNEL, compositionId) as Promise<SessionSnapshot>).catch((err) => {
          throw classifySessionError(err)
        }),
      checkExpression: async (source: string) =>
        JSON.parse(
          (await ipcRenderer.invoke(SESSION_QUERY_EXPRESSION_CHANNEL, JSON.stringify({ op: 'check', source }))) as string,
        ) as ExpressionDiagnostic | null,
      expressionReport: async (itemId: string, property: string, frame: number, compositionId?: string | null) =>
        JSON.parse(
          (await ipcRenderer.invoke(
            SESSION_QUERY_EXPRESSION_CHANNEL,
            JSON.stringify({ op: 'report', itemId, property, frame, compositionId: compositionId ?? null }),
          )) as string,
        ) as ExpressionReport | null,
      evaluateItemAtFrame: async (
        itemId: string,
        frame: number,
        properties?: readonly string[],
        compositionId?: string | null,
      ) =>
        JSON.parse(
          (await ipcRenderer.invoke(
            SESSION_QUERY_EXPRESSION_CHANNEL,
            JSON.stringify({
              op: 'evaluateItem',
              itemId,
              frame,
              properties: properties ? [...properties] : [],
              compositionId: compositionId ?? null,
            }),
          )) as string,
        ) as EvaluatedItemAtFrame | null,
      templatePackage: async (compositionId: string, name: string) =>
        JSON.parse(
          (await ipcRenderer.invoke(
            SESSION_QUERY_EXPRESSION_CHANNEL,
            JSON.stringify({ op: 'templatePackage', compositionId, name }),
          )) as string,
        ) as string,
      setItemExtensionOverlay: (
        compositionId: string | null | undefined,
        itemId: string,
        key: string,
        valueJson: string | null,
      ) =>
        (ipcRenderer.invoke(SESSION_SET_ITEM_EXTENSION_OVERLAY_CHANNEL, compositionId ?? null, itemId, key, valueJson ?? null) as Promise<void>).catch(
          (err) => { throw classifySessionError(err) },
        ),
      saveProject: (destination: string, uiMetadataJson?: string, expectedBaseRevision?: number) =>
        (ipcRenderer.invoke(SESSION_SAVE_PROJECT_CHANNEL, destination, uiMetadataJson, expectedBaseRevision) as Promise<number>).catch(
          (err) => { throw classifySessionError(err) },
        ),
      openWithJournal: (projectJson: string, journalPath: string, media?: Record<string, string>) =>
        (ipcRenderer.invoke(SESSION_OPEN_WITH_JOURNAL_CHANNEL, projectJson, journalPath, media) as Promise<number>).catch(
          (err) => { throw classifySessionError(err) },
        ),
      checkJournal: (journalPath: string) =>
        ipcRenderer.invoke(SESSION_CHECK_JOURNAL_CHANNEL, journalPath) as Promise<JournalStatus>,
      recoverJournal: (journalPath: string, media?: Record<string, string>) =>
        (ipcRenderer.invoke(SESSION_RECOVER_JOURNAL_CHANNEL, journalPath, media) as Promise<number>).catch(
          (err) => { throw classifySessionError(err) },
        ),
      recoverJournalSnapshot: (journalPath: string) =>
        (ipcRenderer.invoke(SESSION_RECOVER_JOURNAL_SNAPSHOT_CHANNEL, journalPath) as Promise<string>).catch(
          (err) => { throw classifySessionError(err) },
        ),
      discardJournal: (journalPath: string) =>
        ipcRenderer.invoke(SESSION_DISCARD_JOURNAL_CHANNEL, journalPath) as Promise<boolean>,
      closeSession: () => ipcRenderer.invoke(SESSION_CLOSE_CHANNEL) as Promise<void>,
      onDelta: (listener: (delta: SessionDelta) => void) => {
        deltaSubscribers.add(listener)
        return () => {
          deltaSubscribers.delete(listener)
        }
      },
      onRecovered: (listener: (event: SessionRecoveredEvent) => void) => {
        recoveredSubscribers.add(listener)
        return () => {
          recoveredSubscribers.delete(listener)
        }
      },
    },
    viewports: {
      attach: (viewportKey: ViewportKey, width: number, height: number, ring?: number) =>
        ipcRenderer.invoke(VIEWPORT_ATTACH_CHANNEL, {
          viewportKey,
          width,
          height,
          ring,
        } satisfies ViewportAttachRequest) as Promise<ViewportAttachment>,
      detach: (viewportKey: ViewportKey) =>
        ipcRenderer.invoke(VIEWPORT_DETACH_CHANNEL, viewportKey) as Promise<boolean>,
      list: () => ipcRenderer.invoke(VIEWPORT_LIST_CHANNEL) as Promise<readonly ViewportAttachment[]>,
      subscribe(viewportKey, onFrame) {
        const set = viewportSubscribers.get(viewportKey) ?? new Set()
        set.add(onFrame)
        viewportSubscribers.set(viewportKey, set)
        return () => {
          set.delete(onFrame)
          if (set.size === 0) viewportSubscribers.delete(viewportKey)
        }
      },
    },
    viewers: {
      open: (key, spec) =>
        ipcRenderer.invoke(VIEWER_OPEN_CHANNEL, { key, spec } satisfies ViewerOpenRequest) as Promise<MediaViewerInfo>,
      close: (key) => ipcRenderer.invoke(VIEWER_CLOSE_CHANNEL, key) as Promise<void>,
      info: (key) => ipcRenderer.invoke(VIEWER_INFO_CHANNEL, key) as Promise<MediaViewerInfo | null>,
      play: (key, from, options = {}) => sendViewer(VIEWER_PLAY_CHANNEL, { key, frame: from, ...options }),
      playReverse: (key, from, speed) => sendViewer(VIEWER_PLAY_REVERSE_CHANNEL, { key, frame: from, speed }),
      stop: (key) => sendViewer(VIEWER_STOP_CHANNEL, { key, frame: 0 }),
      seek: (key, frame) => sendViewer(VIEWER_SEEK_CHANNEL, { key, frame }),
      warm: (key, from, end) => sendViewer(VIEWER_WARM_CHANNEL, { key, frame: from, end }, false),
      startAudio: (key, request, fromFrame) =>
        ipcRenderer.invoke(VIEWER_START_AUDIO_CHANNEL, key, request, fromFrame) as Promise<void>,
      setMonitor: (key, volume, muted) =>
        ipcRenderer.send(VIEWER_SET_MONITOR_CHANNEL, { key, volume, muted } satisfies ViewerMonitorCommand),
      telemetry: (key) => ipcRenderer.invoke(VIEWER_TELEMETRY_CHANNEL, key) as Promise<MediaViewerTelemetry>,
      subscribe(key, onFrame) {
        const set = viewerSubscribers.get(key) ?? new Set()
        set.add(onFrame)
        viewerSubscribers.set(key, set)
        return () => {
          set.delete(onFrame)
          if (set.size === 0) viewerSubscribers.delete(key)
        }
      },
    },
    engine: {
      open: (text, revision, width, height, devicePixelRatio, quality = 1, media, journalPath, compositionId, hdr) =>
        ipcRenderer.invoke(ENGINE_OPEN_CHANNEL, {
          text,
          revision,
          width,
          height,
          devicePixelRatio,
          quality,
          media,
          journalPath,
          compositionId,
          hdr,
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
      writeProjectJsonChecked: (
        relPath: string,
        text: string,
        opts?: CheckedProjectWriteOptions,
      ) =>
        (
          ipcRenderer.invoke(
            WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL,
            relPath,
            text,
            opts,
          ) as Promise<void>
        ).catch((err) => {
          const classified = classifySessionError(err)
          if (isRevisionConflictError(classified)) throw classified
          throw err
        }),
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
      watchProject: (
        projectId: string,
        listener: (event: WorkspaceProjectChangeEvent) => void,
      ) => {
        const subEpoch = projectWatchEpoch
        let listeners = projectWatchSubscribers.get(projectId)
        if (!listeners) {
          listeners = new Set()
          projectWatchSubscribers.set(projectId, listeners)
        }
        listeners.add(listener)
        if (!activeProjectWatchTokens.has(projectId)) {
          const watchToken = ++nextProjectWatchToken
          activeProjectWatchTokens.set(projectId, watchToken)
          void Promise.resolve(
            ipcRenderer.invoke(WORKSPACE_WATCH_PROJECT_CHANNEL, projectId) as Promise<
              boolean | undefined
            >,
          ).then(
            (watched) => {
              if (watched === false && activeProjectWatchTokens.get(projectId) === watchToken) {
                activeProjectWatchTokens.delete(projectId)
              }
            },
            () => {
              if (activeProjectWatchTokens.get(projectId) === watchToken) {
                activeProjectWatchTokens.delete(projectId)
              }
            },
          )
        }
        let active = true
        return () => {
          if (!active) return
          active = false
          if (subEpoch !== projectWatchEpoch) return
          const current = projectWatchSubscribers.get(projectId)
          if (!current) return
          current.delete(listener)
          if (current.size === 0) {
            projectWatchSubscribers.delete(projectId)
            if (activeProjectWatchTokens.delete(projectId)) {
              void Promise.resolve(
                ipcRenderer.invoke(WORKSPACE_UNWATCH_PROJECT_CHANNEL, projectId),
              ).catch(() => {})
            }
          }
        }
      },
    },
    files: {
      pickMediaFiles: (opts?: { readonly multiple?: boolean }) =>
        ipcRenderer.invoke(FILES_PICK_MEDIA_CHANNEL, opts) as Promise<readonly NativeFileInfo[]>,
      pickDirectory: () => ipcRenderer.invoke(FILES_PICK_DIR_CHANNEL) as Promise<string | null>,
      pickOpenFile: (opts?: { readonly filters?: readonly NativeSaveFileFilter[] }) =>
        ipcRenderer.invoke(FILES_PICK_OPEN_CHANNEL, opts) as Promise<string | null>,
      pickSavePath: (opts?: {
        readonly defaultPath?: string
        readonly filters?: readonly NativeSaveFileFilter[]
      }) => ipcRenderer.invoke(FILES_PICK_SAVE_CHANNEL, opts) as Promise<string | null>,
      writeBinaryFile: (destPath: string, data: Uint8Array) =>
        ipcRenderer.invoke(FILES_WRITE_BINARY_CHANNEL, destPath, data) as Promise<WriteBinaryFileResult>,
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
      setMixerLive: (stripId: string, volumeDb?: number, pan?: number) =>
        ipcRenderer.send(AUDIO_SET_MIXER_LIVE_CHANNEL, {
          stripId,
          volumeDb,
          pan,
        } satisfies MixerLiveCommand),
      releaseMixerLive: (stripId: string) => ipcRenderer.send(AUDIO_RELEASE_MIXER_LIVE_CHANNEL, stripId),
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
      renderQueue: {
        snapshot: () =>
          ipcRenderer.invoke(RENDER_QUEUE_SNAPSHOT_CHANNEL) as Promise<NativeRenderQueueSnapshot>,
        list: async () => {
          const snap = (await ipcRenderer.invoke(
            RENDER_QUEUE_SNAPSHOT_CHANNEL,
          )) as NativeRenderQueueSnapshot
          return snap.jobs
        },
        enqueue: (spec: NativeRenderQueueJobSpec) =>
          ipcRenderer.invoke(RENDER_QUEUE_ENQUEUE_CHANNEL, spec) as Promise<NativeRenderQueueJob>,
        remove: (jobId: string) =>
          ipcRenderer.invoke(RENDER_QUEUE_REMOVE_CHANNEL, jobId) as Promise<boolean>,
        reorder: (jobId: string, newIndex: number) =>
          ipcRenderer.invoke(RENDER_QUEUE_REORDER_CHANNEL, jobId, newIndex) as Promise<boolean>,
        moveJob: (jobId: string, delta: number) =>
          ipcRenderer.invoke(RENDER_QUEUE_MOVE_JOB_CHANNEL, jobId, delta) as Promise<boolean>,
        pause: () => ipcRenderer.invoke(RENDER_QUEUE_SET_PAUSED_CHANNEL, true) as Promise<void>,
        resume: () => ipcRenderer.invoke(RENDER_QUEUE_SET_PAUSED_CHANNEL, false) as Promise<void>,
        setPaused: (paused: boolean) =>
          ipcRenderer.invoke(RENDER_QUEUE_SET_PAUSED_CHANNEL, paused) as Promise<void>,
        cancel: (jobId: string) =>
          ipcRenderer.invoke(RENDER_QUEUE_CANCEL_CHANNEL, jobId) as Promise<boolean>,
        retry: (jobId: string) =>
          ipcRenderer.invoke(RENDER_QUEUE_RETRY_CHANNEL, jobId) as Promise<boolean>,
        clearCompleted: () =>
          ipcRenderer.invoke(RENDER_QUEUE_CLEAR_COMPLETED_CHANNEL) as Promise<number>,
        clearAll: () => ipcRenderer.invoke(RENDER_QUEUE_CLEAR_ALL_CHANNEL) as Promise<number>,
        subscribe: (listener: (snapshot: NativeRenderQueueSnapshot) => void) => {
          renderQueueSubscribers.add(listener)
          return () => {
            renderQueueSubscribers.delete(listener)
          }
        },
      },
    },
    color: {
      builtinConfigs: () => ipcRenderer.invoke(COLOR_BUILTIN_CONFIGS_CHANNEL) as Promise<string[]>,
      describeConfig: (config: string) =>
        ipcRenderer.invoke(COLOR_DESCRIBE_CONFIG_CHANNEL, config) as Promise<ColorConfigDescription>,
      computeShotColorMatch: (sourceRgba: Uint8Array, referenceRgba: Uint8Array) =>
        ipcRenderer.invoke(
          COLOR_COMPUTE_SHOT_MATCH_CHANNEL,
          sourceRgba,
          referenceRgba,
        ) as Promise<ShotColorMatchResult>,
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
      models: () => ipcRenderer.invoke(AI_MODELS_CHANNEL) as Promise<readonly TranscriptionModel[]>,
      downloadModel: (modelId: string, onProgress?: (progress: ModelDownloadProgress) => void) =>
        withDownloadProgress(
          modelId,
          onProgress,
          () => ipcRenderer.invoke(AI_DOWNLOAD_MODEL_CHANNEL, modelId) as Promise<void>,
        ),
      cancelModelDownload: (modelId: string) =>
        ipcRenderer.invoke(AI_CANCEL_MODEL_DOWNLOAD_CHANNEL, modelId) as Promise<void>,
      removeModel: (modelId: string) => ipcRenderer.invoke(AI_REMOVE_MODEL_CHANNEL, modelId) as Promise<boolean>,
      reservation: (modelId: string, seconds: number) =>
        ipcRenderer.invoke(AI_RESERVATION_CHANNEL, modelId, seconds) as Promise<MemoryReservation>,
      transcribe: (request: TranscribeRequest, onProgress?: (progress: TranscribeProgress) => void) =>
        withTranscribeProgress(
          request.jobId,
          onProgress,
          () => ipcRenderer.invoke(AI_TRANSCRIBE_CHANNEL, request) as Promise<NativeTranscript>,
        ),
      cancelTranscription: (jobId: string) =>
        ipcRenderer.invoke(AI_TRANSCRIBE_CANCEL_CHANNEL, jobId) as Promise<void>,
      pauses: (transcript: NativeTranscript, minGapSeconds: number, window?: SourceSpan) =>
        ipcRenderer.invoke(AI_PAUSES_CHANNEL, transcript, minGapSeconds, window) as Promise<readonly SourceSpan[]>,
    },
    captions: {
      openFile: () =>
        ipcRenderer.invoke(CAPTIONS_OPEN_FILE_CHANNEL) as Promise<{
          readonly path: string
          readonly format: SubtitleFileFormat
          readonly cues: readonly SubtitleCue[]
        } | null>,
      forTimeline: (transcripts: readonly { readonly mediaId: string; readonly transcript: NativeTranscript }[]) =>
        ipcRenderer.invoke(CAPTIONS_FOR_TIMELINE_CHANNEL, transcripts) as Promise<readonly SubtitleCue[]>,
      saveFile: (cues: readonly SubtitleCue[], format: SubtitleFileFormat, defaultName?: string) =>
        ipcRenderer.invoke(CAPTIONS_SAVE_FILE_CHANNEL, cues, format, defaultName) as Promise<string | null>,
      writeBeside: (cues: readonly SubtitleCue[], videoPath: string) =>
        ipcRenderer.invoke(CAPTIONS_WRITE_BESIDE_CHANNEL, cues, videoPath) as Promise<string>,
    },
    projectCollect: {
      collect: (request: ProjectCollectRequest) =>
        ipcRenderer.invoke(PROJECT_COLLECT_CHANNEL, request) as Promise<ProjectCollectSummary>,
    },
    secondMonitor: {
      listDisplays: () =>
        ipcRenderer.invoke(SECOND_MONITOR_LIST_DISPLAYS_CHANNEL) as Promise<readonly TransmitDisplayInfo[]>,
      getState: () => ipcRenderer.invoke(SECOND_MONITOR_GET_STATE_CHANNEL) as Promise<SecondMonitorState>,
      open: (openOptions?: SecondMonitorOpenOptions) =>
        ipcRenderer.invoke(SECOND_MONITOR_OPEN_CHANNEL, openOptions) as Promise<SecondMonitorState>,
      close: () => ipcRenderer.invoke(SECOND_MONITOR_CLOSE_CHANNEL) as Promise<SecondMonitorState>,
      toggle: (openOptions?: SecondMonitorOpenOptions) =>
        ipcRenderer.invoke(SECOND_MONITOR_TOGGLE_CHANNEL, openOptions) as Promise<SecondMonitorState>,
      onStateChange: (listener: (state: SecondMonitorState) => void) => {
        secondMonitorSubscribers.add(listener)
        return () => {
          secondMonitorSubscribers.delete(listener)
        }
      },
    },
    audioPlugins: {
      defaultSearchPaths: () =>
        ipcRenderer.invoke(AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL) as Promise<readonly string[]>,
      scan: (scanOptions?: AudioPluginScanOptions) =>
        ipcRenderer.invoke(AUDIO_PLUGINS_SCAN_CHANNEL, scanOptions) as Promise<AudioPluginScanReport>,
      probe: (pluginPath: string, probeOptions?: AudioPluginProbeOptions) =>
        ipcRenderer.invoke(
          AUDIO_PLUGINS_PROBE_CHANNEL,
          pluginPath,
          probeOptions,
        ) as Promise<readonly AudioPluginDescriptor[]>,
      computePdc: (strips: readonly PdcStripInput[]) =>
        ipcRenderer.invoke(AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL, strips) as Promise<PdcPlan>,
      openWindow: (request: AudioPluginWindowOpenRequest) =>
        ipcRenderer.invoke(PLUGIN_WINDOW_CHANNELS.open, request) as Promise<AudioPluginWindowState>,
      resizeWindow: (stripId: string, slotId: string, width: number, height: number) =>
        ipcRenderer.invoke(PLUGIN_WINDOW_CHANNELS.resize, {
          stripId,
          slotId,
          width,
          height,
        }) as Promise<AudioPluginWindowState | null>,
      closeWindow: (stripId: string, slotId: string) =>
        ipcRenderer.invoke(PLUGIN_WINDOW_CHANNELS.close, { stripId, slotId }) as Promise<boolean>,
      closeAllWindows: () =>
        ipcRenderer.invoke(PLUGIN_WINDOW_CHANNELS.closeAll) as Promise<number>,
      listWindows: () =>
        ipcRenderer.invoke(PLUGIN_WINDOW_CHANNELS.list) as Promise<readonly AudioPluginWindowState[]>,
      onWindowClosed: (listener: (info: { readonly stripId: string; readonly slotId: string }) => void) => {
        pluginWindowClosedSubscribers.add(listener)
        return () => {
          pluginWindowClosedSubscribers.delete(listener)
        }
      },
    },
    plugins: {
      scanOfxPlugins: (scanOptions?: OfxScanOptions) =>
        ipcRenderer.invoke(PLUGINS_SCAN_OFX_CHANNEL, scanOptions) as Promise<OfxScanReportInfo>,
      listOfxPlugins: () =>
        ipcRenderer.invoke(PLUGINS_LIST_OFX_CHANNEL) as Promise<readonly OfxPluginDescriptorInfo[]>,
      getOfxPluginParams: (pluginId: string, bundlePath?: string) =>
        ipcRenderer.invoke(
          PLUGINS_GET_OFX_PARAMS_CHANNEL,
          pluginId,
          bundlePath,
        ) as Promise<readonly OfxParamDescriptorInfo[]>,
      reloadOfxPlugin: (instanceId: string) =>
        ipcRenderer.invoke(PLUGINS_RELOAD_OFX_CHANNEL, instanceId) as Promise<OfxReloadResult>,
      ofxCrashEvents: (drain?: boolean) =>
        ipcRenderer.invoke(PLUGINS_OFX_CRASH_EVENTS_CHANNEL, drain) as Promise<readonly OfxCrashEventInfo[]>,
      validateWasmPlugin: (wasmPath: string, validateOptions?: WasmValidateOptions) =>
        ipcRenderer.invoke(
          PLUGINS_VALIDATE_WASM_CHANNEL,
          wasmPath,
          validateOptions,
        ) as Promise<WasmPluginDescriptorInfo>,
      listWasmPlugins: () =>
        ipcRenderer.invoke(PLUGINS_LIST_WASM_CHANNEL) as Promise<readonly WasmPluginDescriptorInfo[]>,
      importAeBridgeJson: (aeBridgeJson: string, projectNameOverride?: string) =>
        ipcRenderer.invoke(
          PLUGINS_IMPORT_AE_BRIDGE_JSON_CHANNEL,
          aeBridgeJson,
          projectNameOverride,
        ) as Promise<AeBridgeImportResult>,
    },
    interchange: {
      export: async (
        projectJson: string,
        format: InterchangeFormatName | string,
        interchangeOptions?: InterchangeOptionsInfo,
      ) => {
        const res = (await ipcRenderer.invoke(
          INTERCHANGE_EXPORT_CHANNEL,
          projectJson,
          format,
          interchangeOptions,
        )) as InterchangeExportResult
        return {
          ...res,
          bytes: res.bytes instanceof Uint8Array ? res.bytes : new Uint8Array(res.bytes),
        }
      },
      import: (
        bytes: Uint8Array,
        format: InterchangeFormatName | string,
        interchangeOptions?: InterchangeOptionsInfo,
      ) =>
        ipcRenderer.invoke(
          INTERCHANGE_IMPORT_CHANNEL,
          bytes,
          format,
          interchangeOptions,
        ) as Promise<InterchangeImportResult>,
      exportFile: (
        projectJson: string,
        outPath: string,
        format?: InterchangeFormatName | string,
        interchangeOptions?: InterchangeOptionsInfo,
      ) =>
        ipcRenderer.invoke(
          INTERCHANGE_EXPORT_FILE_CHANNEL,
          projectJson,
          outPath,
          format,
          interchangeOptions,
        ) as Promise<readonly InterchangeWarningInfo[]>,
      importFile: (
        inPath: string,
        format?: InterchangeFormatName | string,
        interchangeOptions?: InterchangeOptionsInfo,
      ) =>
        ipcRenderer.invoke(
          INTERCHANGE_IMPORT_FILE_CHANNEL,
          inPath,
          format,
          interchangeOptions,
        ) as Promise<InterchangeImportResult>,
    },
    multicam: {
      syncAudio: (request: SyncMulticamAudioRequest) =>
        ipcRenderer.invoke(MULTICAM_SYNC_AUDIO_CHANNEL, request) as Promise<MulticamSyncResult>,
      syncTimecode: (request: SyncMulticamTimecodeRequest) =>
        ipcRenderer.invoke(MULTICAM_SYNC_TIMECODE_CHANNEL, request) as Promise<MulticamSyncResult>,
      gridHitTest: (layout: MulticamGridLayoutName, nx: number, ny: number) =>
        ipcRenderer.invoke(MULTICAM_GRID_HIT_TEST_CHANNEL, layout, nx, ny) as Promise<number | null>,
    },
    tracker: {
      trackPoint: (request: TrackPointRequest) =>
        ipcRenderer.invoke(TRACKER_POINT_CHANNEL, request) as Promise<PointTrackCurve | TwoPointTrackCurve>,
      trackPlanar: (request: TrackPlanarRequest) =>
        ipcRenderer.invoke(TRACKER_PLANAR_CHANNEL, request) as Promise<PlanarTrackCurve>,
      trackMask: (request: TrackMaskRequest) =>
        ipcRenderer.invoke(TRACKER_MASK_CHANNEL, request) as Promise<MaskTrackCurve>,
      solveCameraTrack: (request: SolveCameraTrackRequest) =>
        ipcRenderer.invoke(TRACKER_SOLVE_CAMERA_CHANNEL, request) as Promise<CameraSolveResult>,
      computeGroundPlane: (request: ComputeGroundPlaneRequest) =>
        ipcRenderer.invoke(
          TRACKER_COMPUTE_GROUND_PLANE_CHANNEL,
          request,
        ) as Promise<GroundPlaneAlignment | GroundPlaneFit>,
    },
    roto: {
      modelStatus: () => ipcRenderer.invoke(ROTO_MODEL_STATUS_CHANNEL) as Promise<RotoModelStatus>,
      installModelPart: (fileName: string) =>
        ipcRenderer.invoke(ROTO_INSTALL_MODEL_PART_CHANNEL, fileName) as Promise<void>,
      removeModel: () => ipcRenderer.invoke(ROTO_REMOVE_MODEL_CHANNEL) as Promise<boolean>,
      promptHash: (promptsJson: string) =>
        ipcRenderer.invoke(ROTO_PROMPT_HASH_CHANNEL, promptsJson) as Promise<string>,
      capabilities: () => ipcRenderer.invoke(ROTO_CAPABILITIES_CHANNEL) as Promise<RotoCapabilities>,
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
