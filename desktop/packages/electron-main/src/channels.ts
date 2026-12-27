import type { MediaViewerKey, MediaViewerSpec } from '@editor/host-bridge'

export const FRAMES_INFO_CHANNEL = 'editor:frames:info'
export const ENGINE_OPEN_CHANNEL = 'editor:engine:open'
export const PLAY_CHANNEL = 'editor:playback:play'
export const PLAY_REVERSE_CHANNEL = 'editor:playback:playReverse'
export const STOP_CHANNEL = 'editor:playback:stop'
export const SEEK_CHANNEL = 'editor:playback:seek'
export const PLAYBACK_SET_CAMERA_VIEW_CHANNEL = 'editor:playback:setCameraView'
export const PLAYBACK_SET_MULTICAM_VIEW_CHANNEL = 'editor:playback:setMulticamView'
export const DOCUMENT_SNAPSHOT_CHANNEL = 'editor:document:snapshot'
export const DOCUMENT_PATCH_CHANNEL = 'editor:document:patch'
export const DOCUMENT_PREVIEW_COMMAND_CHANNEL = 'editor:document:previewCommand'
export const DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL = 'editor:document:clearPreviewPatch'
export const SESSION_APPLY_COMMAND_CHANNEL = 'editor:session:applyCommand'
export const SESSION_UNDO_CHANNEL = 'editor:session:undo'
export const SESSION_REDO_CHANNEL = 'editor:session:redo'
export const SESSION_REVISION_CHANNEL = 'editor:session:revision'
export const SESSION_PROJECT_JSON_CHANNEL = 'editor:session:projectJson'
export const SESSION_SNAPSHOT_CHANNEL = 'editor:session:snapshot'
export const SESSION_QUERY_EXPRESSION_CHANNEL = 'editor:session:queryExpression'
export const SESSION_SET_ITEM_EXTENSION_OVERLAY_CHANNEL = 'editor:session:setItemExtensionOverlay'
export const SESSION_SAVE_PROJECT_CHANNEL = 'editor:session:saveProject'
export const SESSION_OPEN_WITH_JOURNAL_CHANNEL = 'editor:session:openWithJournal'
export const SESSION_CHECK_JOURNAL_CHANNEL = 'editor:session:checkJournal'
export const SESSION_RECOVER_JOURNAL_CHANNEL = 'editor:session:recoverJournal'
export const SESSION_RECOVER_JOURNAL_SNAPSHOT_CHANNEL = 'editor:session:recoverJournalSnapshot'
export const SESSION_DISCARD_JOURNAL_CHANNEL = 'editor:session:discardJournal'
export const SESSION_CLOSE_CHANNEL = 'editor:session:close'
export const SESSION_DELTA_EVENT_CHANNEL = 'editor:session:deltaEvent'
export const SESSION_RECOVERED_EVENT_CHANNEL = 'editor:session:recovered'
export const VIEWPORT_ATTACH_CHANNEL = 'editor:viewport:attach'
export const VIEWPORT_DETACH_CHANNEL = 'editor:viewport:detach'
export const VIEWPORT_LIST_CHANNEL = 'editor:viewport:list'
export const SCOPES_CONFIGURE_CHANNEL = 'editor:scopes:configure'
export const AUDIO_SET_MONITOR_CHANNEL = 'editor:audio:setMonitor'
export const AUDIO_TELEMETRY_CHANNEL = 'editor:audio:telemetry'
export const AUDIO_SET_MIXER_LIVE_CHANNEL = 'editor:audio:setMixerLive'
export const AUDIO_RELEASE_MIXER_LIVE_CHANNEL = 'editor:audio:releaseMixerLive'
export const AUDIO_REQUEST_MICROPHONE_CHANNEL = 'editor:audio:requestMicrophone'
export const ENGINE_START_AUDIO_CHANNEL = 'editor:engine:startAudio'
export const ENGINE_RAM_PREVIEW_CHANNEL = 'editor:engine:ramPreview'
export const ENGINE_CACHE_STATUS_CHANNEL = 'editor:engine:cacheStatus'
export const ENGINE_CLEAR_RAM_CACHE_CHANNEL = 'editor:engine:clearRamCache'
export const ENGINE_CLOSE_CHANNEL = 'editor:engine:close'
export const ENGINE_CACHE_STATUS_EVENT_CHANNEL = 'editor:engine:cacheStatusEvent'
export const LIVE_LOG_CHANNEL = 'editor:diagnostics:liveLog'

export const VIEWER_OPEN_CHANNEL = 'editor:viewer:open'
export const VIEWER_CLOSE_CHANNEL = 'editor:viewer:close'
export const VIEWER_INFO_CHANNEL = 'editor:viewer:info'
export const VIEWER_PLAY_CHANNEL = 'editor:viewer:play'
export const VIEWER_PLAY_REVERSE_CHANNEL = 'editor:viewer:playReverse'
export const VIEWER_STOP_CHANNEL = 'editor:viewer:stop'
export const VIEWER_SEEK_CHANNEL = 'editor:viewer:seek'
export const VIEWER_WARM_CHANNEL = 'editor:viewer:warm'
export const VIEWER_START_AUDIO_CHANNEL = 'editor:viewer:startAudio'
export const VIEWER_SET_MONITOR_CHANNEL = 'editor:viewer:setMonitor'
export const VIEWER_TELEMETRY_CHANNEL = 'editor:viewer:telemetry'

export const MEDIA_VIEWER_KEYS: readonly MediaViewerKey[] = ['source', 'trim-in', 'trim-out']

export function isMediaViewerKey(value: unknown): value is MediaViewerKey {
  return typeof value === 'string' && (MEDIA_VIEWER_KEYS as readonly string[]).includes(value)
}

export const WORKSPACE_GET_STATE_CHANNEL = 'editor:workspace:getState'
export const WORKSPACE_CHOOSE_DIR_CHANNEL = 'editor:workspace:chooseDirectory'
export const WORKSPACE_SELECT_DIR_CHANNEL = 'editor:workspace:selectDirectory'
export const WORKSPACE_FORGET_DIR_CHANNEL = 'editor:workspace:forgetDirectory'
export const WORKSPACE_READ_BYTES_CHANNEL = 'editor:workspace:readBytes'
export const WORKSPACE_READ_TEXT_CHANNEL = 'editor:workspace:readText'
export const WORKSPACE_WRITE_BYTES_CHANNEL = 'editor:workspace:writeBytes'
export const WORKSPACE_WRITE_TEXT_CHANNEL = 'editor:workspace:writeText'
export const WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL = 'editor:workspace:writeProjectChecked'
export const WORKSPACE_STAT_CHANNEL = 'editor:workspace:stat'
export const WORKSPACE_LIST_CHANNEL = 'editor:workspace:list'
export const WORKSPACE_ENSURE_DIR_CHANNEL = 'editor:workspace:ensureDir'
export const WORKSPACE_REMOVE_CHANNEL = 'editor:workspace:remove'
export const WORKSPACE_RESOLVE_PATH_CHANNEL = 'editor:workspace:resolvePath'
export const WORKSPACE_WATCH_PROJECT_CHANNEL = 'editor:workspace:watchProject'
export const WORKSPACE_UNWATCH_PROJECT_CHANNEL = 'editor:workspace:unwatchProject'
export const WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL = 'editor:workspace:projectChanged'
export const WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL = 'editor:workspace:projectWatchersReset'
export const WORKSPACE_WATCH_INDEX_CHANNEL = 'editor:workspace:watchIndex'
export const WORKSPACE_UNWATCH_INDEX_CHANNEL = 'editor:workspace:unwatchIndex'
export const WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL = 'editor:workspace:indexChanged'
export const WORKSPACE_INDEX_WATCHERS_RESET_EVENT_CHANNEL = 'editor:workspace:indexWatchersReset'

export const FILES_PICK_MEDIA_CHANNEL = 'editor:files:pickMediaFiles'
export const FILES_PICK_DIR_CHANNEL = 'editor:files:pickDirectory'
export const FILES_PICK_SAVE_CHANNEL = 'editor:files:pickSavePath'
export const FILES_PICK_OPEN_CHANNEL = 'editor:files:pickOpenFile'
export const FILES_STAT_PATHS_CHANNEL = 'editor:files:statPaths'
export const FILES_SCAN_FOLDER_CHANNEL = 'editor:files:scanFolderForMedia'
export const FILES_MEDIA_URL_CHANNEL = 'editor:files:mediaUrl'
export const FILES_SHOW_IN_FOLDER_CHANNEL = 'editor:files:showItemInFolder'
export const FILES_WRITE_BINARY_CHANNEL = 'editor:files:writeBinaryFile'

export const EXPORT_CAPABILITIES_CHANNEL = 'editor:export:capabilities'
export const EXPORT_START_CHANNEL = 'editor:export:start'
export const EXPORT_PROGRESS_CHANNEL = 'editor:export:progress'
export const EXPORT_CANCEL_CHANNEL = 'editor:export:cancel'

export const RENDER_QUEUE_SNAPSHOT_CHANNEL = 'editor:renderQueue:snapshot'
export const RENDER_QUEUE_ENQUEUE_CHANNEL = 'editor:renderQueue:enqueue'
export const RENDER_QUEUE_REMOVE_CHANNEL = 'editor:renderQueue:remove'
export const RENDER_QUEUE_REORDER_CHANNEL = 'editor:renderQueue:reorder'
export const RENDER_QUEUE_MOVE_JOB_CHANNEL = 'editor:renderQueue:moveJob'
export const RENDER_QUEUE_SET_PAUSED_CHANNEL = 'editor:renderQueue:setPaused'
export const RENDER_QUEUE_CANCEL_CHANNEL = 'editor:renderQueue:cancel'
export const RENDER_QUEUE_RETRY_CHANNEL = 'editor:renderQueue:retry'
export const RENDER_QUEUE_CLEAR_COMPLETED_CHANNEL = 'editor:renderQueue:clearCompleted'
export const RENDER_QUEUE_CLEAR_ALL_CHANNEL = 'editor:renderQueue:clearAll'
export const RENDER_QUEUE_SNAPSHOT_EVENT_CHANNEL = 'editor:renderQueue:snapshotEvent'

export const COLOR_BUILTIN_CONFIGS_CHANNEL = 'editor:color:builtinConfigs'
export const COLOR_DESCRIBE_CONFIG_CHANNEL = 'editor:color:describeConfig'
export const COLOR_COMPUTE_SHOT_MATCH_CHANNEL = 'editor:color:computeShotMatch'

export const AUDIO_PLUGINS_DEFAULT_SEARCH_PATHS_CHANNEL = 'editor:audioPlugins:defaultSearchPaths'
export const AUDIO_PLUGINS_SCAN_CHANNEL = 'editor:audioPlugins:scan'
export const AUDIO_PLUGINS_PROBE_CHANNEL = 'editor:audioPlugins:probe'
export const AUDIO_PLUGINS_COMPUTE_PDC_CHANNEL = 'editor:audioPlugins:computePdc'

export const PLUGINS_SCAN_OFX_CHANNEL = 'editor:plugins:scanOfx'
export const PLUGINS_LIST_OFX_CHANNEL = 'editor:plugins:listOfx'
export const PLUGINS_GET_OFX_PARAMS_CHANNEL = 'editor:plugins:getOfxParams'
export const PLUGINS_RELOAD_OFX_CHANNEL = 'editor:plugins:reloadOfx'
export const PLUGINS_OFX_CRASH_EVENTS_CHANNEL = 'editor:plugins:ofxCrashEvents'
export const PLUGINS_VALIDATE_WASM_CHANNEL = 'editor:plugins:validateWasm'
export const PLUGINS_LIST_WASM_CHANNEL = 'editor:plugins:listWasm'
export const PLUGINS_IMPORT_AE_BRIDGE_JSON_CHANNEL = 'editor:plugins:importAeBridgeJson'

export const INTERCHANGE_EXPORT_CHANNEL = 'editor:interchange:export'
export const INTERCHANGE_IMPORT_CHANNEL = 'editor:interchange:import'
export const INTERCHANGE_EXPORT_FILE_CHANNEL = 'editor:interchange:exportFile'
export const INTERCHANGE_IMPORT_FILE_CHANNEL = 'editor:interchange:importFile'

export const MULTICAM_SYNC_AUDIO_CHANNEL = 'editor:multicam:syncAudio'
export const MULTICAM_SYNC_TIMECODE_CHANNEL = 'editor:multicam:syncTimecode'
export const MULTICAM_GRID_HIT_TEST_CHANNEL = 'editor:multicam:gridHitTest'

export const TRACKER_POINT_CHANNEL = 'editor:tracker:trackPoint'
export const TRACKER_PLANAR_CHANNEL = 'editor:tracker:trackPlanar'
export const TRACKER_MASK_CHANNEL = 'editor:tracker:trackMask'
export const TRACKER_SOLVE_CAMERA_CHANNEL = 'editor:tracker:solveCameraTrack'
export const TRACKER_COMPUTE_GROUND_PLANE_CHANNEL = 'editor:tracker:computeGroundPlane'

export const ROTO_MODEL_STATUS_CHANNEL = 'editor:roto:modelStatus'
export const ROTO_INSTALL_MODEL_PART_CHANNEL = 'editor:roto:installModelPart'
export const ROTO_REMOVE_MODEL_CHANNEL = 'editor:roto:removeModel'
export const ROTO_PROMPT_HASH_CHANNEL = 'editor:roto:promptHash'
export const ROTO_CAPABILITIES_CHANNEL = 'editor:roto:capabilities'

export const STABILIZATION_METHODS_CHANNEL = 'editor:stabilization:methods'
export const STABILIZATION_PROBE_CHANNEL = 'editor:stabilization:probe'

export const SHELL_OPEN_EXTERNAL_CHANNEL = 'editor:shell:openExternal'
export const CLOUD_AUTH_STATUS_CHANNEL = 'editor:cloudAuth:status'
export const CLOUD_AUTH_REQUEST_CHANNEL = 'editor:cloudAuth:request'
export const CLOUD_AUTH_SET_TOKEN_CHANNEL = 'editor:cloudAuth:setToken'
export const CLOUD_AUTH_SIGN_OUT_CHANNEL = 'editor:cloudAuth:signOut'

export const AI_MODELS_CHANNEL = 'editor:ai:models'
export const AI_DOWNLOAD_MODEL_CHANNEL = 'editor:ai:downloadModel'
export const AI_CANCEL_MODEL_DOWNLOAD_CHANNEL = 'editor:ai:cancelModelDownload'
export const AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL = 'editor:ai:modelDownloadProgress'
export const AI_REMOVE_MODEL_CHANNEL = 'editor:ai:removeModel'
export const AI_RESERVATION_CHANNEL = 'editor:ai:reservation'
export const AI_TRANSCRIBE_CHANNEL = 'editor:ai:transcribe'
export const AI_TRANSCRIBE_CANCEL_CHANNEL = 'editor:ai:cancelTranscription'
export const AI_TRANSCRIBE_PROGRESS_CHANNEL = 'editor:ai:transcribeProgress'
export const AI_PAUSES_CHANNEL = 'editor:ai:pauses'
export const AI_SONG_BEATS_CHANNEL = 'editor:ai:songBeats'
export const AI_SCENE_CUTS_CHANNEL = 'editor:ai:sceneCuts'

export const CAPTIONS_OPEN_FILE_CHANNEL = 'editor:captions:openFile'
export const CAPTIONS_FOR_TIMELINE_CHANNEL = 'editor:captions:forTimeline'
export const CAPTIONS_SAVE_FILE_CHANNEL = 'editor:captions:saveFile'
export const CAPTIONS_WRITE_BESIDE_CHANNEL = 'editor:captions:writeBeside'

export const PROJECT_COLLECT_CHANNEL = 'editor:project:collect'

export const SECOND_MONITOR_LIST_DISPLAYS_CHANNEL = 'editor:secondMonitor:listDisplays'
export const SECOND_MONITOR_GET_STATE_CHANNEL = 'editor:secondMonitor:getState'
export const SECOND_MONITOR_OPEN_CHANNEL = 'editor:secondMonitor:open'
export const SECOND_MONITOR_CLOSE_CHANNEL = 'editor:secondMonitor:close'
export const SECOND_MONITOR_TOGGLE_CHANNEL = 'editor:secondMonitor:toggle'
export const SECOND_MONITOR_STATE_EVENT_CHANNEL = 'editor:secondMonitor:stateEvent'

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

/** A progress push for one job: the transcription `jobId` or the downloading `modelId`. */
export interface KeyedProgressEvent<T> {
  readonly key: string
  readonly progress: T
}

export interface AudioMonitorCommand {
  volume: number
  muted: boolean
}

export interface MixerLiveCommand {
  stripId: string
  volumeDb?: number
  pan?: number
}

export interface ScopeConfigureCommand {
  enabled: boolean
  mode: string
  intensity?: number
}

export interface EngineOpenRequest {
  text: string
  revision: number
  width: number
  height: number
  devicePixelRatio: number
  quality?: number
  media?: Record<string, string>
  journalPath?: string
  compositionId?: string | null
  hdr?: boolean
}

export interface SessionApplyCommandRequest {
  commandJson: string
  baseRevision?: number
  media?: Record<string, string>
}

export interface ViewportAttachRequest {
  viewportKey: string
  width: number
  height: number
  ring?: number
}

export interface DocumentCommand {
  text: string
  revision: number
  media?: Record<string, string>
}

export interface PreviewCommandRequest {
  commandJson: string
  compositionId?: string
}

export interface PlaybackCommand {
  request: number
  frame: number
  end?: number
  rate?: { num: number; den: number }
  loopFrom?: number
  speed?: number
}

export interface LiveLogEventPayload {
  source: 'preload' | 'renderer' | 'presenter'
  event: string
  level?: 'info' | 'warn' | 'error'
  data?: Record<string, unknown>
}

export interface ViewerOpenRequest {
  key: MediaViewerKey
  spec: MediaViewerSpec
}

/** One transport command for a media viewer; `request` comes from the preload's counter for that key. */
export interface ViewerCommand {
  key: MediaViewerKey
  request: number
  frame: number
  end?: number
  rate?: { num: number; den: number }
  loopFrom?: number
  speed?: number
}

export interface ViewerMonitorCommand {
  key: MediaViewerKey
  volume: number
  muted: boolean
}

export const HOST_NETWORK_POLICY_CHANNEL = 'editor:network-policy'
