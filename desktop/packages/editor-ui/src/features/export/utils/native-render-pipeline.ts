import type { ExportJobRequest } from '@editor/host-bridge'
import type { AudioEqSettings } from '@/types/audio'
import type { CompositionInputProps, ExportSettings, ExtendedExportSettings } from '@/types/export'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import type { NativeMasterFormat } from '@/studio/export/presets'
import {
  resolveDeliveryAudioCodec,
  type ExportAlphaMode,
} from './alpha-delivery'
import {
  buildProjectMediaMap,
  collectShadowPiecePaths,
  safePieceRelativePath,
} from '@/shared/projects/media-map'
import { usePlaybackStore } from '@/shared/state/playback'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import {
  buildTimelineFromStores,
  uiKeyframesToCanonical21,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
  useMarkersStore,
  useTimelineSettingsStore,
  useTransitionsStore,
} from '../deps/timeline'
import { useProjectStore } from '../deps/projects'
import { useMediaLibraryStore } from '../deps/media-library'
import { materializeVirtualTranscriptCaptionsOnTimeline } from '../deps/caption-items'
import { withoutSubtitleItems } from './export-subtitles'
import {
  getAudioBitrateForQuality,
  getDefaultAudioCodec,
  getPreferredContainerForCodec,
  getSupportedCodecs,
  mapToClientSettings,
  selectFallbackVideoCodec,
  validateSettings,
  type ClientAudioContainer,
  type ClientCodec,
  type ClientExportSettings,
  type ClientRenderResult,
  type ClientVideoContainer,
  type RenderProgress,
} from '@/infrastructure/export/client-export-settings'

export interface NativeProjectPayload {
  projectJson: string
  mediaFiles: Record<string, string>
  fromFrame?: number
  toFrame?: number
}

export function isExtendedSettings(
  settings: ExportSettings | ExtendedExportSettings,
): settings is ExtendedExportSettings {
  return 'mode' in settings
}

export interface ResolvedClientSettings {
  clientSettings: ClientExportSettings
  exportMode: 'video' | 'audio'
  renderWholeProject: boolean
  codecFallback?: ClientCodec
}

export function mapRequestedClientSettings(
  settings: ExportSettings | ExtendedExportSettings,
  fps: number,
): Omit<ResolvedClientSettings, 'codecFallback'> {
  const extended = isExtendedSettings(settings)
  const exportMode = extended ? settings.mode : 'video'
  const videoContainer = extended ? settings.videoContainer : undefined
  const audioContainer = extended ? settings.audioContainer : undefined
  const subtitleMode = extended ? (settings.subtitleMode ?? 'burn') : 'burn'
  const renderWholeProject = extended ? (settings.renderWholeProject ?? false) : false
  const clientSettings = mapToClientSettings(settings, fps)

  if (exportMode === 'video' && videoContainer) {
    clientSettings.container = videoContainer as ClientVideoContainer
  } else if (exportMode === 'audio' && audioContainer) {
    clientSettings.container = audioContainer as ClientAudioContainer
    clientSettings.mode = 'audio'
    clientSettings.audioCodec = getDefaultAudioCodec(audioContainer)
    clientSettings.audioBitrate = getAudioBitrateForQuality(settings.quality)
  }

  clientSettings.mode = exportMode
  clientSettings.subtitleMode = exportMode === 'video' ? subtitleMode : 'off'

  return { clientSettings, exportMode, renderWholeProject }
}

export async function resolveClientSettings(
  settings: ExportSettings | ExtendedExportSettings,
  fps: number,
): Promise<ResolvedClientSettings> {
  const extended = isExtendedSettings(settings)
  const videoContainer = extended ? settings.videoContainer : undefined
  const { clientSettings, exportMode, renderWholeProject } = mapRequestedClientSettings(settings, fps)

  let codecFallback: ClientCodec | undefined
  if (exportMode === 'video') {
    const validation = validateSettings(clientSettings)
    if (!validation.valid) throw new Error(validation.error)

    const exportBridge = typeof window !== 'undefined' ? window.editorHost?.export : undefined
    if (exportBridge) {
      return { clientSettings, exportMode, renderWholeProject, codecFallback }
    }

    const supportedCodecs = await getSupportedCodecs({
      width: clientSettings.resolution.width,
      height: clientSettings.resolution.height,
      bitrate: clientSettings.videoBitrate,
    })

    if (!supportedCodecs.includes(clientSettings.codec)) {
      const containerFallback = selectFallbackVideoCodec(
        supportedCodecs,
        clientSettings.container as ClientVideoContainer,
      )
      if (containerFallback) {
        clientSettings.codec = containerFallback
        codecFallback = containerFallback
      } else if (videoContainer) {
        throw new Error(
          `The selected ${videoContainer.toUpperCase()} format is not supported here. Try a different format or codec.`,
        )
      } else {
        const browserFallback = selectFallbackVideoCodec(supportedCodecs)
        if (!browserFallback) throw new Error('No supported video codecs available')
        clientSettings.codec = browserFallback
        clientSettings.container = getPreferredContainerForCodec(browserFallback)
        codecFallback = browserFallback
      }
    }
  }

  return { clientSettings, exportMode, renderWholeProject, codecFallback }
}

export interface NativePayloadSnapshot {
  tracks: TimelineTrack[]
  items: TimelineItem[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
  fps: number
  width: number
  height: number
  backgroundColor?: string
  busAudioEq?: AudioEqSettings
  masterBusDb?: number
  colorManaged?: boolean
}

export function buildNativeProjectPayload(range?: {
  inPoint?: number | null
  outPoint?: number | null
  /** Leaves out every subtitle item (the captions the export's subtitle mode governs). */
  omitSubtitles?: boolean
  /** Authoritative queued job snapshot; when provided, live timeline stores are never consulted. */
  snapshot?: NativePayloadSnapshot
}): NativeProjectPayload {
  const currentProject = useProjectStore.getState().currentProject
  if (!currentProject && !range?.snapshot) {
    throw new Error('No active project to export')
  }
  const snapshot = range?.snapshot
  let timeline: Record<string, unknown>
  let effectiveFps: number
  let effectiveWidth: number
  let effectiveHeight: number
  let effectiveMetadata: Record<string, unknown>
  let masterBusDb: number
  let busAudioEq: AudioEqSettings | null

  if (snapshot) {
    const storedComps = useCompositionsStore.getState().compositions
    const serializedComps = storedComps.map((comp) => ({
      ...comp,
      tracks: comp.tracks.map((track) => ({ ...track, items: [] })),
      ...(comp.keyframes?.length ? { keyframes: uiKeyframesToCanonical21(comp.keyframes) } : {}),
    }))
    timeline = {
      tracks: snapshot.tracks.map((track) => ({ ...track, items: [] })),
      items: snapshot.items,
      ...(snapshot.transitions.length > 0 ? { transitions: snapshot.transitions } : {}),
      ...(snapshot.keyframes.length > 0
        ? { keyframes: uiKeyframesToCanonical21(snapshot.keyframes) }
        : {}),
      ...(serializedComps.length > 0 ? { compositions: serializedComps } : {}),
    }
    effectiveFps = snapshot.fps
    effectiveWidth = snapshot.width
    effectiveHeight = snapshot.height
    effectiveMetadata = {
      ...(currentProject?.metadata ?? {}),
      width: snapshot.width,
      height: snapshot.height,
      fps: snapshot.fps,
      ...(snapshot.backgroundColor !== undefined ? { backgroundColor: snapshot.backgroundColor } : {}),
    }
    masterBusDb = snapshot.masterBusDb ?? 0
    busAudioEq = snapshot.busAudioEq ?? null
  } else {
    void useItemsStore.getState()
    void useTransitionsStore.getState()
    void useKeyframesStore.getState()
    void useMarkersStore.getState()
    void useCompositionsStore.getState()
    void useTimelineSettingsStore.getState()

    timeline = buildTimelineFromStores() as unknown as Record<string, unknown>
    if (Array.isArray(timeline.keyframes)) {
      timeline.keyframes = uiKeyframesToCanonical21(timeline.keyframes)
    }
    if (Array.isArray(timeline.compositions)) {
      timeline.compositions = (timeline.compositions as Array<Record<string, unknown>>).map((comp) =>
        Array.isArray(comp.keyframes)
          ? { ...comp, keyframes: uiKeyframesToCanonical21(comp.keyframes) }
          : comp,
      )
    }
    delete timeline.currentFrame
    delete timeline.zoomLevel
    delete timeline.scrollPosition
    const playback = usePlaybackStore.getState()
    effectiveFps = currentProject!.metadata.fps || 30
    effectiveWidth = currentProject!.metadata.width
    effectiveHeight = currentProject!.metadata.height
    effectiveMetadata = { ...currentProject!.metadata }
    masterBusDb = playback.masterBusDb
    busAudioEq = playback.busAudioEq ?? null
  }

  if (range?.omitSubtitles) {
    if (Array.isArray(timeline.items)) timeline.items = withoutSubtitleItems(timeline.items)
    if (Array.isArray(timeline.compositions)) {
      timeline.compositions = (timeline.compositions as Array<Record<string, unknown>>).map((comp) =>
        Array.isArray(comp.items) ? { ...comp, items: withoutSubtitleItems(comp.items) } : comp,
      )
    }
  } else {
    timeline = materializeVirtualTranscriptCaptionsOnTimeline(
      timeline,
      effectiveFps,
      effectiveWidth,
      effectiveHeight,
    )
  }

  const mediaState = useMediaLibraryStore.getState()
  const projectMedia = (currentProject as ({ media?: Record<string, string> } | null))?.media
  const allItems: unknown[] = [
    ...(Array.isArray(timeline.items) ? timeline.items : []),
    ...(Array.isArray(timeline.compositions)
      ? (timeline.compositions as Array<{ items?: unknown[] }>).flatMap((c) => c.items ?? [])
      : []),
  ]
  const mediaFiles = buildProjectMediaMap(
    mediaState.mediaItems,
    getWorkspaceRoot(),
    projectMedia,
    allItems,
  )
  const { rootFolderHandle: _handle, ...file } = (currentProject ?? {
    id: 'export-snapshot',
    name: 'Export',
    description: '',
    createdAt: 0,
    updatedAt: 0,
    duration: 0,
    metadata: effectiveMetadata,
  }) as Record<string, unknown> & { rootFolderHandle?: unknown }
  const projectFile = {
    ...file,
    metadata: effectiveMetadata,
    schemaVersion: '2.1',
    ...(Object.keys(mediaFiles).length > 0 ? { media: mediaFiles } : {}),
    timeline: {
      ...timeline,
      masterBusDb,
      busAudioEq,
    },
  }
  return {
    projectJson: JSON.stringify(projectFile),
    mediaFiles,
    ...(range?.inPoint != null ? { fromFrame: Math.max(0, Math.round(range.inPoint)) } : {}),
    ...(range?.outPoint != null ? { toFrame: Math.max(0, Math.round(range.outPoint)) } : {}),
  }
}

export interface RunRenderArgs {
  clientSettings: ClientExportSettings
  exportMode: 'video' | 'audio'
  composition: CompositionInputProps
  signal: AbortSignal
  onProgress: (progress: RenderProgress) => void
  native?: { format: NativeMasterFormat; path: string; bitrate: number }
  outPath?: string
  nativePayload?: NativeProjectPayload
  /** HDR transfer for a colour-managed project; the exporter then needs `hevc_main10`. */
  hdr?: ExportJobRequest['hdr']
  /** Optional Rust delivery codec override (e.g. `prores_4444`, `webm_vp9_alpha`, `exr_16f`, `dnxhr_hqx`, `av1`). */
  deliveryCodec?: string
  /** Optional alpha preservation mode for alpha-capable codecs. */
  alphaMode?: ExportAlphaMode
  /** Optional audio codec override (`aac`, `pcm_s16le`, `pcm_s24le`, `opus`, `none`). */
  audioCodec?: string
}

export interface RunRenderOutcome {
  result: ClientRenderResult
  renderPath: 'worker' | 'main-thread'
  fallbackReason?: string
}

export function mapNativeCodecs(
  clientSettings: ClientExportSettings,
  nativeFormat?: NativeMasterFormat,
  deliveryCodec?: string,
  explicitAudioCodec?: string,
): { codec: string; audioCodec: string; mimeType: string } {
  if (deliveryCodec) {
    const c = deliveryCodec.trim().toLowerCase()
    const audioCodec = explicitAudioCodec ?? resolveDeliveryAudioCodec(c, 'aac')
    if (c.includes('vp9') || c.includes('webm')) {
      return { codec: c, audioCodec, mimeType: 'video/webm' }
    }
    if (c.startsWith('prores') || c.startsWith('dnxhr')) {
      return { codec: c, audioCodec, mimeType: 'video/quicktime' }
    }
    if (c.startsWith('exr') || c.startsWith('openexr')) {
      return { codec: c, audioCodec, mimeType: 'image/x-exr' }
    }
    if (c.startsWith('png')) {
      return { codec: c, audioCodec, mimeType: 'image/png' }
    }
    return { codec: c, audioCodec, mimeType: 'video/mp4' }
  }
  if (nativeFormat === 'prores-422-hq') {
    return { codec: 'prores_422_hq', audioCodec: explicitAudioCodec ?? 'pcm_s24le', mimeType: 'video/quicktime' }
  }
  if (nativeFormat === 'hevc-main10') {
    return { codec: 'hevc_main10', audioCodec: explicitAudioCodec ?? 'aac', mimeType: 'video/mp4' }
  }
  if (clientSettings.container === 'webm' || clientSettings.codec === 'vp9') {
    return { codec: 'webm_vp9_alpha', audioCodec: explicitAudioCodec ?? 'opus', mimeType: 'video/webm' }
  }
  if (clientSettings.codec === 'av1') {
    return { codec: 'av1', audioCodec: explicitAudioCodec ?? 'aac', mimeType: 'video/mp4' }
  }
  if (clientSettings.container === 'mov') {
    const audioCodec =
      explicitAudioCodec ?? (clientSettings.audioCodec === 'pcm-s16' ? 'pcm_s16le' : 'pcm_s24le')
    return { codec: 'prores_422', audioCodec, mimeType: 'video/quicktime' }
  }
  if (clientSettings.codec === 'avc') {
    return { codec: 'h264', audioCodec: explicitAudioCodec ?? 'aac', mimeType: 'video/mp4' }
  }
  return { codec: 'hevc_main10', audioCodec: explicitAudioCodec ?? 'aac', mimeType: 'video/mp4' }
}

async function assertShadowPiecesPresent(
  projectJson: string,
  mediaFiles: Record<string, string>,
): Promise<void> {
  const statPaths = typeof window !== 'undefined' ? window.editorHost?.files?.statPaths : undefined
  if (!statPaths) return
  let parsed: { timeline?: { items?: unknown[]; compositions?: Array<{ items?: unknown[] }> } }
  try {
    parsed = JSON.parse(projectJson) as typeof parsed
  } catch {
    return
  }
  const items: unknown[] = [
    ...(Array.isArray(parsed.timeline?.items) ? parsed.timeline.items : []),
    ...(Array.isArray(parsed.timeline?.compositions)
      ? parsed.timeline.compositions.flatMap((c) => (Array.isArray(c.items) ? c.items : []))
      : []),
  ]
  const pieces = collectShadowPiecePaths(items)
  if (pieces.length === 0) return

  const cleanRoot = getWorkspaceRoot()?.replace(/[/\\]+$/, '') ?? null
  const candidatePaths: string[] = []
  for (const piece of pieces) {
    const rawPath = safePieceRelativePath(piece.path) ?? ''
    const jobId = typeof piece.jobId === 'string' ? piece.jobId : ''
    const mapped =
      (rawPath && mediaFiles[rawPath]) ||
      (jobId && mediaFiles[jobId]) ||
      (cleanRoot && rawPath ? `${cleanRoot}/${rawPath}` : '')
    if (!mapped) {
      throw new Error('A shadow-removed piece is missing from disk; restore it before exporting.')
    }
    if (!candidatePaths.includes(mapped)) candidatePaths.push(mapped)
  }

  const stats = await statPaths(candidatePaths)
  for (const p of candidatePaths) {
    const info = stats[p]
    if (!info || info.size <= 0) {
      throw new Error('A shadow-removed piece file is missing or empty; restore or re-download it before exporting.')
    }
  }
}

export async function runRender({
  clientSettings,
  composition,
  signal,
  onProgress,
  native,
  outPath,
  nativePayload,
  hdr,
  deliveryCodec,
  alphaMode,
  audioCodec: explicitAudioCodec,
}: RunRenderArgs): Promise<RunRenderOutcome> {
  const exportBridge = typeof window !== 'undefined' ? window.editorHost?.export : undefined
  if (!exportBridge) {
    throw new Error('Native export requires the Electron desktop host bridge')
  }
  if (signal.aborted) {
    throw new DOMException('Export cancelled', 'AbortError')
  }

  const targetPath = native?.path ?? outPath
  if (!targetPath) {
    throw new Error('Export destination path is required for native export')
  }

  const payload = nativePayload ?? buildNativeProjectPayload()
  await assertShadowPiecesPresent(payload.projectJson, payload.mediaFiles)
  const { codec, audioCodec, mimeType } = mapNativeCodecs(
    clientSettings,
    native?.format,
    deliveryCodec,
    explicitAudioCodec,
  )

  onProgress({
    phase: 'preparing',
    progress: 0,
    totalFrames: composition.durationInFrames ?? 0,
  })

  const jobRequest: ExportJobRequest = {
    projectJson: payload.projectJson,
    mediaFiles: payload.mediaFiles,
    outPath: targetPath,
    codec,
    audioCodec,
    width: clientSettings.resolution.width,
    height: clientSettings.resolution.height,
    bitRate: native?.bitrate ?? clientSettings.videoBitrate,
    audioBitRate: clientSettings.audioBitrate,
    fromFrame: payload.fromFrame,
    toFrame: payload.toFrame,
    overwrite: true,
    ...(hdr ? { hdr } : {}),
    ...(alphaMode && alphaMode !== 'none' ? { alphaMode } : {}),
  }
  const jobId = await exportBridge.start(jobRequest)

  const onAbort = () => {
    void exportBridge.cancel(jobId)
  }
  signal.addEventListener('abort', onAbort, { once: true })

  try {
    for (;;) {
      if (signal.aborted) {
        await exportBridge.cancel(jobId)
        throw new DOMException('Export cancelled', 'AbortError')
      }
      const p = await exportBridge.progress(jobId)
      if (p.status === 'done') {
        onProgress({
          phase: 'finalizing',
          progress: 100,
          currentFrame: p.doneFrames,
          totalFrames: p.totalFrames,
        })
        const duration =
          (p.summary?.frames ?? p.totalFrames) / Math.max(1, clientSettings.fps || composition.fps || 30)
        return {
          result: {
            blob: new Blob([], { type: mimeType }),
            mimeType,
            duration,
            fileSize: p.summary?.bytes ?? 0,
            directOutput: true,
          },
          renderPath: 'worker',
        }
      }
      if (p.status === 'cancelled') {
        throw new DOMException('Export cancelled', 'AbortError')
      }
      if (p.status === 'error' || p.status === 'missing') {
        throw new Error(p.error ?? 'Native export failed')
      }
      onProgress({
        phase: 'encoding',
        progress: Math.min(99, Math.max(0, Math.round(p.progress * 100))),
        currentFrame: p.doneFrames,
        totalFrames: p.totalFrames,
        message: p.fps > 0 ? `${p.fps.toFixed(1)} fps` : undefined,
      })
      await new Promise((r) => setTimeout(r, 100))
    }
  } finally {
    signal.removeEventListener('abort', onAbort)
  }
}
