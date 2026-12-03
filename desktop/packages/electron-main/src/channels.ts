/** The IPC channel the main process answers the frame stream's `info()` on (ElectronHostBridge). */
export const FRAMES_INFO_CHANNEL = 'editor:frames:info'
/** The IPC channel the renderer uses to open (or reopen) the native engine for the preview viewport. */
export const ENGINE_OPEN_CHANNEL = 'editor:engine:open'
/** The channels the page's transport commands go to the main process on. */
export const PLAY_CHANNEL = 'editor:playback:play'
export const STOP_CHANNEL = 'editor:playback:stop'
export const SEEK_CHANNEL = 'editor:playback:seek'
/** The channels the editor's document goes to the main process on (M3). */
export const DOCUMENT_SNAPSHOT_CHANNEL = 'editor:document:snapshot'
export const DOCUMENT_PATCH_CHANNEL = 'editor:document:patch'
/** The channel the scopes panel uses to enable/configure the native GPU scope stream (Wave 7D). */
export const SCOPES_CONFIGURE_CHANNEL = 'editor:scopes:configure'
/** Native Rust real-time audio monitor & clock/VU telemetry channels (M9). */
export const AUDIO_SET_MONITOR_CHANNEL = 'editor:audio:setMonitor'
export const AUDIO_TELEMETRY_CHANNEL = 'editor:audio:telemetry'
export const AUDIO_REQUEST_MICROPHONE_CHANNEL = 'editor:audio:requestMicrophone'
/** Synchronized audio start + native RAM Preview channels. */
export const ENGINE_START_AUDIO_CHANNEL = 'editor:engine:startAudio'
export const ENGINE_RAM_PREVIEW_CHANNEL = 'editor:engine:ramPreview'
export const ENGINE_CACHE_STATUS_CHANNEL = 'editor:engine:cacheStatus'
export const ENGINE_CLEAR_RAM_CACHE_CHANNEL = 'editor:engine:clearRamCache'
export const ENGINE_CLOSE_CHANNEL = 'editor:engine:close'
export const ENGINE_CACHE_STATUS_EVENT_CHANNEL = 'editor:engine:cacheStatusEvent'
/** Live JSONL diagnostic log channel from preload/renderer/presenter to main process. */
export const LIVE_LOG_CHANNEL = 'editor:diagnostics:liveLog'

/** Native disk workspace & file-picker IPC channels (M8a). */
export const WORKSPACE_GET_STATE_CHANNEL = 'editor:workspace:getState'
export const WORKSPACE_CHOOSE_DIR_CHANNEL = 'editor:workspace:chooseDirectory'
export const WORKSPACE_SELECT_DIR_CHANNEL = 'editor:workspace:selectDirectory'
export const WORKSPACE_FORGET_DIR_CHANNEL = 'editor:workspace:forgetDirectory'
export const WORKSPACE_READ_BYTES_CHANNEL = 'editor:workspace:readBytes'
export const WORKSPACE_READ_TEXT_CHANNEL = 'editor:workspace:readText'
export const WORKSPACE_WRITE_BYTES_CHANNEL = 'editor:workspace:writeBytes'
export const WORKSPACE_WRITE_TEXT_CHANNEL = 'editor:workspace:writeText'
export const WORKSPACE_STAT_CHANNEL = 'editor:workspace:stat'
export const WORKSPACE_LIST_CHANNEL = 'editor:workspace:list'
export const WORKSPACE_ENSURE_DIR_CHANNEL = 'editor:workspace:ensureDir'
export const WORKSPACE_REMOVE_CHANNEL = 'editor:workspace:remove'
export const WORKSPACE_RESOLVE_PATH_CHANNEL = 'editor:workspace:resolvePath'

export const FILES_PICK_MEDIA_CHANNEL = 'editor:files:pickMediaFiles'
export const FILES_PICK_DIR_CHANNEL = 'editor:files:pickDirectory'
export const FILES_PICK_SAVE_CHANNEL = 'editor:files:pickSavePath'
export const FILES_STAT_PATHS_CHANNEL = 'editor:files:statPaths'
export const FILES_SCAN_FOLDER_CHANNEL = 'editor:files:scanFolderForMedia'
export const FILES_MEDIA_URL_CHANNEL = 'editor:files:mediaUrl'

/** Native Rust multi-codec export IPC channels (M10). */
export const EXPORT_CAPABILITIES_CHANNEL = 'editor:export:capabilities'
export const EXPORT_START_CHANNEL = 'editor:export:start'
export const EXPORT_PROGRESS_CHANNEL = 'editor:export:progress'
export const EXPORT_CANCEL_CHANNEL = 'editor:export:cancel'

/** Native Rust stabilization methods & clip probe IPC channels (M11). */
export const STABILIZATION_METHODS_CHANNEL = 'editor:stabilization:methods'
export const STABILIZATION_PROBE_CHANNEL = 'editor:stabilization:probe'

/** Safe shell & encrypted cloud session IPC channels (M11). */
export const SHELL_OPEN_EXTERNAL_CHANNEL = 'editor:shell:openExternal'
export const CLOUD_AUTH_STATUS_CHANNEL = 'editor:cloudAuth:status'
export const CLOUD_AUTH_REQUEST_CHANNEL = 'editor:cloudAuth:request'
export const CLOUD_AUTH_SET_TOKEN_CHANNEL = 'editor:cloudAuth:setToken'
export const CLOUD_AUTH_SIGN_OUT_CHANNEL = 'editor:cloudAuth:signOut'

/** Lazy native AI utilityProcess & disk model cache IPC channels (M11). */
export const AI_TRANSCRIBE_CHANNEL = 'editor:ai:transcribe'
export const AI_TRANSCRIBE_CANCEL_CHANNEL = 'editor:ai:cancelTranscription'
export const AI_TRANSCRIBE_PROGRESS_CHANNEL = 'editor:ai:transcribeProgress'
export const AI_MODELS_DIR_CHANNEL = 'editor:ai:models:dir'
export const AI_MODELS_LIST_CHANNEL = 'editor:ai:models:list'
export const AI_MODELS_DELETE_CHANNEL = 'editor:ai:models:delete'

/** Native Rust media pipeline IPC channels (M8b). */
export const MEDIA_PROBE_CHANNEL = 'editor:media:probe'
export const MEDIA_THUMBNAIL_CHANNEL = 'editor:media:extractThumbnail'
export const MEDIA_FILMSTRIP_CHANNEL = 'editor:media:extractFilmstrip'
export const MEDIA_PROXY_GENERATE_CHANNEL = 'editor:media:generateProxy'
export const MEDIA_PROXY_CANCEL_CHANNEL = 'editor:media:cancelProxy'
export const MEDIA_PROXY_HAS_CHANNEL = 'editor:media:hasProxy'
export const MEDIA_PROXY_DELETE_CHANNEL = 'editor:media:deleteProxy'
export const MEDIA_PROXY_SET_PREVIEW_CHANNEL = 'editor:media:setPreviewProxies'
export const MEDIA_PROXY_PROGRESS_CHANNEL = 'editor:media:proxyProgress'
export const MEDIA_WAVEFORM_CHANNEL = 'editor:media:extractWaveform'
export const MEDIA_RENDER_PROJECT_FRAME_CHANNEL = 'editor:media:renderProjectFrame'

export interface AudioMonitorCommand {
  volume: number
  muted: boolean
}

export interface ScopeConfigureCommand {
  enabled: boolean
  mode: string
  intensity?: number
}

/** What `editor:engine:open` carries. */
export interface EngineOpenRequest {
  text: string
  revision: number
  width: number
  height: number
  devicePixelRatio: number
  quality?: number
  media?: Record<string, string>
}

/** What a document push carries: the project file or the patch, its revision, the files of media it adds. */
export interface DocumentCommand {
  text: string
  revision: number
  media?: Record<string, string>
}

/** What a transport command carries: its number (the page counts its requests), its frame, and a play's options. */
export interface PlaybackCommand {
  request: number
  frame: number
  end?: number
  rate?: { num: number; den: number }
  loopFrom?: number
}

export interface LiveLogEventPayload {
  source: 'preload' | 'renderer' | 'presenter'
  event: string
  level?: 'info' | 'warn' | 'error'
  data?: Record<string, unknown>
}
