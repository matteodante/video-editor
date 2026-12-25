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
  safePieceRelativePath,
} from '@/shared/projects/media-map'
import { i18n } from '@/i18n'
import { clipSourcePosition, type ClipTiming } from '@/studio/speed/position'
import { usePlaybackStore } from '@/shared/state/playback'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import {
  buildTimelineFromStores,
  scene3dFields,
  type Scene3dFields,
  uiKeyframesToCanonical21,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
  useMarkersStore,
  useTimelineSettingsStore,
  useTransitionsStore,
} from '../deps/timeline'
import { getEffectiveCompositionsForExport } from '../deps/timeline-compositions'
import { useProjectStore } from '../deps/projects'
import { useMediaLibraryStore } from '../deps/media-library'
import { materializeVirtualTranscriptCaptionsOnTimeline } from '../deps/caption-items'
import { withoutSubtitleItems } from './export-subtitles'
import {
  getAudioBitrateForQuality,
  getDefaultAudioCodec,
  mapToClientSettings,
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
  const { clientSettings, exportMode, renderWholeProject } = mapRequestedClientSettings(settings, fps)

  if (exportMode === 'video') {
    const validation = validateSettings(clientSettings)
    if (!validation.valid) throw new Error(validation.error)
  }

  return { clientSettings, exportMode, renderWholeProject }
}

export interface FrozenNativePayload {
  payload: NativeProjectPayload
  omitSubtitles: boolean
}

export interface NativePayloadSnapshot extends Scene3dFields {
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
  audioBuses?: unknown[]
  colorManaged?: boolean
  frozenNativePayload?: FrozenNativePayload
}

export function buildNativeProjectPayload(range?: {
  inPoint?: number | null
  outPoint?: number | null
  /** Leaves out every subtitle item (the captions the export's subtitle mode governs). */
  omitSubtitles?: boolean
  /** Authoritative queued job snapshot; when provided, live timeline stores are never consulted. */
  snapshot?: NativePayloadSnapshot
}): NativeProjectPayload {
  const snapshot = range?.snapshot
  if (
    snapshot?.frozenNativePayload &&
    Boolean(range?.omitSubtitles) === snapshot.frozenNativePayload.omitSubtitles
  ) {
    const { projectJson, mediaFiles } = snapshot.frozenNativePayload.payload
    return {
      projectJson,
      mediaFiles: { ...mediaFiles },
      ...(range?.inPoint != null ? { fromFrame: Math.max(0, Math.round(range.inPoint)) } : {}),
      ...(range?.outPoint != null ? { toFrame: Math.max(0, Math.round(range.outPoint)) } : {}),
    }
  }
  const currentProject = useProjectStore.getState().currentProject
  if (!currentProject && !snapshot) {
    throw new Error('No active project to export')
  }
  let timeline: Record<string, unknown>
  let effectiveFps: number
  let effectiveWidth: number
  let effectiveHeight: number
  let effectiveMetadata: Record<string, unknown>
  let masterBusDb: number
  let busAudioEq: AudioEqSettings | null

  if (snapshot) {
    const storedComps = getEffectiveCompositionsForExport()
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
      ...(snapshot.audioBuses?.length ? { audioBuses: snapshot.audioBuses } : {}),
      ...scene3dFields(snapshot),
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
    masterBusDb =
      typeof timeline.masterBusDb === 'number' ? timeline.masterBusDb : playback.masterBusDb
    busAudioEq = (timeline.busAudioEq as AudioEqSettings | undefined) ?? null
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

function mapNativeCodecs(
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

interface SerializedPiece {
  readonly jobId?: unknown
  readonly path?: unknown
  readonly startFrame?: unknown
  readonly frames?: unknown
}

interface SerializedShadowRange {
  readonly jobId?: unknown
  readonly startFrame?: unknown
  readonly endFrame?: unknown
}

interface NormalizedPiece {
  readonly raw: SerializedPiece
  readonly jobId: string
  readonly startFrame: number
  readonly frames: number
}

interface NormalizedRange {
  readonly jobId: string
  readonly startFrame: number
  readonly endFrame: number
}

interface SerializedTimelineItem extends ClipTiming {
  readonly id?: unknown
  readonly trackId?: unknown
  readonly visible?: unknown
  readonly isGuide?: unknown
  readonly enabled?: unknown
  readonly disabled?: unknown
  readonly from?: unknown
  readonly durationInFrames?: number
  readonly compositionId?: unknown
  readonly timeRemap?: unknown
  readonly motionBlur?: { readonly shutterDegrees?: number; readonly smoothSlowMotion?: unknown }
  readonly shadowRemoval?: { readonly pieces?: unknown; readonly ranges?: unknown } | null
}

interface SerializedTimelineScope {
  readonly id?: unknown
  readonly fps?: unknown
  readonly tracks?: ReadonlyArray<{ readonly id?: unknown; readonly visible?: unknown }>
  readonly items?: readonly unknown[]
  readonly keyframes?: readonly unknown[]
}

function hasSerializedTimeRemapKeyframes(keyframes: readonly unknown[] | undefined, itemId: unknown): boolean {
  if (!Array.isArray(keyframes) || typeof itemId !== 'string') return false
  for (const raw of keyframes) {
    if (!raw || typeof raw !== 'object') continue
    const entry = raw as { itemId?: unknown; lanes?: unknown; properties?: unknown }
    if (entry.itemId !== itemId) continue
    const lists = [entry.lanes, entry.properties]
    for (const list of lists) {
      if (!Array.isArray(list)) continue
      for (const rawProp of list) {
        if (!rawProp || typeof rawProp !== 'object') continue
        const prop = rawProp as { property?: unknown; keyframes?: unknown }
        if (prop.property === 'timeRemap' && Array.isArray(prop.keyframes) && prop.keyframes.length > 0) {
          return true
        }
      }
    }
  }
  return false
}

/** Matches Rust `resolve_shadow_piece_index` (`crates/editor-engine/src/scene/shadow.rs`). */
function resolveSerializedShadowPieceIndex(
  pieces: readonly NormalizedPiece[],
  ranges: readonly NormalizedRange[],
  sourceFrame: number,
): number | null {
  let newestCovering: number | null = null
  for (let index = pieces.length - 1; index >= 0; index--) {
    const piece = pieces[index]!
    const pieceFrame = sourceFrame - piece.startFrame
    if (pieceFrame < 0 || pieceFrame >= piece.frames) continue
    if (
      piece.jobId &&
      ranges.some(
        (range) =>
          range.jobId === piece.jobId &&
          range.startFrame <= sourceFrame &&
          sourceFrame < range.endFrame,
      )
    ) {
      return index
    }
    newestCovering ??= index
  }
  return newestCovering
}

function activeSerializedShadowPiecesInRange(
  rawPieces: readonly unknown[],
  rawRanges: readonly unknown[],
  srcMin: number,
  srcMax: number,
): SerializedPiece[] {
  const rangeStart = Math.max(0, Math.floor(srcMin))
  const rangeEnd = Math.floor(srcMax) + 1
  if (!(rangeEnd > rangeStart)) return []

  const pieces: NormalizedPiece[] = []
  for (const raw of rawPieces) {
    if (!raw || typeof raw !== 'object') continue
    const piece = raw as SerializedPiece
    const startFrame = typeof piece.startFrame === 'number' && Number.isFinite(piece.startFrame)
      ? Math.floor(piece.startFrame)
      : 0
    const frames = typeof piece.frames === 'number' && Number.isFinite(piece.frames)
      ? Math.floor(piece.frames)
      : 0
    if (frames <= 0) continue
    pieces.push({
      raw: piece,
      jobId: typeof piece.jobId === 'string' ? piece.jobId : '',
      startFrame,
      frames,
    })
  }
  if (pieces.length === 0) return []

  const ranges: NormalizedRange[] = []
  for (const raw of rawRanges) {
    if (!raw || typeof raw !== 'object') continue
    const range = raw as SerializedShadowRange
    const startFrame = typeof range.startFrame === 'number' && Number.isFinite(range.startFrame)
      ? Math.floor(range.startFrame)
      : 0
    const endFrame = typeof range.endFrame === 'number' && Number.isFinite(range.endFrame)
      ? Math.floor(range.endFrame)
      : 0
    const jobId = typeof range.jobId === 'string' ? range.jobId : ''
    if (jobId && endFrame > startFrame) {
      ranges.push({ jobId, startFrame, endFrame })
    }
  }

  const boundarySet = new Set<number>([rangeStart, rangeEnd])
  for (const piece of pieces) {
    if (piece.startFrame > rangeStart && piece.startFrame < rangeEnd) boundarySet.add(piece.startFrame)
    const pieceEnd = piece.startFrame + piece.frames
    if (pieceEnd > rangeStart && pieceEnd < rangeEnd) boundarySet.add(pieceEnd)
  }
  for (const range of ranges) {
    if (range.startFrame > rangeStart && range.startFrame < rangeEnd) boundarySet.add(range.startFrame)
    if (range.endFrame > rangeStart && range.endFrame < rangeEnd) boundarySet.add(range.endFrame)
  }
  const pts = Array.from(boundarySet).sort((a, b) => a - b)

  const neededIndices = new Set<number>()
  for (let i = 0; i < pts.length - 1; i++) {
    const a = pts[i]!
    const b = pts[i + 1]!
    if (!(b > a)) continue
    const winner = resolveSerializedShadowPieceIndex(pieces, ranges, a)
    if (winner !== null) neededIndices.add(winner)
  }

  return Array.from(neededIndices, (index) => pieces[index]!.raw)
}

function collectShadowPiecesInRange(
  parsed: {
    readonly metadata?: { readonly fps?: unknown }
    readonly timeline?: SerializedTimelineScope & { readonly compositions?: readonly SerializedTimelineScope[] }
  },
  fromFrame: number,
  toFrame: number,
): SerializedPiece[] {
  const timeline = parsed.timeline
  if (!timeline) return []
  const rootFps =
    typeof parsed.metadata?.fps === 'number' && parsed.metadata.fps > 0 ? parsed.metadata.fps : 30
  const compById = new Map<string, SerializedTimelineScope>()
  for (const comp of timeline.compositions ?? []) {
    if (typeof comp.id === 'string' && comp.id) compById.set(comp.id, comp)
  }

  const needed: SerializedPiece[] = []
  const visiting = new Set<string>()

  const scanScope = (
    scope: SerializedTimelineScope,
    scopeStart: number,
    scopeEnd: number,
    scopeFps: number,
  ) => {
    const hiddenTracks = new Set<string>()
    for (const track of scope.tracks ?? []) {
      if (typeof track.id === 'string' && track.visible === false) hiddenTracks.add(track.id)
    }
    for (const raw of scope.items ?? []) {
      if (!raw || typeof raw !== 'object') continue
      const item = raw as SerializedTimelineItem
      if (
        item.visible === false ||
        item.isGuide === true ||
        item.enabled === false ||
        item.disabled === true
      ) {
        continue
      }
      if (typeof item.trackId === 'string' && hiddenTracks.has(item.trackId)) continue
      const itemFrom = typeof item.from === 'number' && Number.isFinite(item.from) ? item.from : 0
      const itemDuration =
        typeof item.durationInFrames === 'number' && Number.isFinite(item.durationInFrames)
          ? item.durationInFrames
          : 0
      const overlapStart = Math.max(itemFrom, scopeStart)
      const overlapEnd = Math.min(itemFrom + itemDuration, scopeEnd)
      if (!(overlapEnd > overlapStart)) continue

      const firstClip = Math.max(0, Math.floor(overlapStart - itemFrom))
      const lastClip = Math.min(Math.floor(itemDuration) - 1, Math.ceil(overlapEnd - itemFrom) - 1)
      if (lastClip < firstClip) continue

      if (item.type === 'composition' && typeof item.compositionId === 'string') {
        if (visiting.has(item.compositionId)) continue
        const comp = compById.get(item.compositionId)
        if (!comp) continue
        const compFps = typeof comp.fps === 'number' && comp.fps > 0 ? comp.fps : scopeFps
        visiting.add(item.compositionId)
        try {
          if (item.timeRemap !== undefined || hasSerializedTimeRemapKeyframes(scope.keyframes, item.id)) {
            scanScope(comp, 0, Number.POSITIVE_INFINITY, compFps)
          } else {
            const compTiming: ClipTiming = { ...item, sourceFps: item.sourceFps ?? compFps }
            const s0 = clipSourcePosition(compTiming, firstClip, scopeFps).frame
            const s1 = clipSourcePosition(compTiming, lastClip, scopeFps).frame
            scanScope(comp, Math.max(0, Math.min(s0, s1)), Math.max(s0, s1) + 1, compFps)
          }
        } finally {
          visiting.delete(item.compositionId)
        }
        continue
      }

      if (item.type !== 'video') continue
      const pieces = item.shadowRemoval?.pieces
      if (!Array.isArray(pieces) || pieces.length === 0) continue

      const s0 = clipSourcePosition(item, firstClip, scopeFps).frame
      const s1 = clipSourcePosition(item, lastClip, scopeFps).frame
      const hasMotionBlur =
        item.motionBlur !== undefined &&
        ((item.motionBlur.shutterDegrees ?? 0) > 0 || item.motionBlur.smoothSlowMotion !== undefined)
      const pad = hasMotionBlur ? 2 : 0
      const srcMin = Math.min(s0, s1) - pad
      const srcMax = Math.max(s0, s1) + pad

      const ranges = Array.isArray(item.shadowRemoval?.ranges) ? item.shadowRemoval.ranges : []
      needed.push(...activeSerializedShadowPiecesInRange(pieces, ranges, srcMin, srcMax))
    }
  }

  scanScope(timeline, fromFrame, toFrame, rootFps)
  return needed
}

export async function assertShadowPiecesPresent(
  projectJson: string,
  mediaFiles: Record<string, string>,
  range?: { readonly fromFrame?: number; readonly toFrame?: number },
): Promise<void> {
  const statPaths = typeof window !== 'undefined' ? window.editorHost?.files?.statPaths : undefined
  if (!statPaths) return
  let parsed: {
    metadata?: { fps?: unknown }
    timeline?: SerializedTimelineScope & { compositions?: SerializedTimelineScope[] }
  }
  try {
    parsed = JSON.parse(projectJson) as typeof parsed
  } catch {
    return
  }
  const fromFrame = range?.fromFrame != null ? Math.max(0, Math.round(range.fromFrame)) : 0
  const toFrame =
    range?.toFrame != null ? Math.max(fromFrame, Math.round(range.toFrame)) : Number.POSITIVE_INFINITY
  const pieces = collectShadowPiecesInRange(parsed, fromFrame, toFrame)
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
      throw new Error(
        i18n.t('export.errors.missingShadowPiecePath', {
          defaultValue: 'A shadow-removed piece is missing from disk; restore it before exporting.',
        }),
      )
    }
    if (!candidatePaths.includes(mapped)) candidatePaths.push(mapped)
  }

  const stats = await statPaths(candidatePaths)
  for (const p of candidatePaths) {
    const info = stats[p]
    if (!info || info.size <= 0) {
      throw new Error(
        i18n.t('export.errors.missingShadowPieceFile', {
          defaultValue:
            'A shadow-removed piece file is missing or empty; restore or re-download it before exporting.',
        }),
      )
    }
  }
}

export async function runRender({
  clientSettings,
  exportMode,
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
  if (exportMode === 'audio' || clientSettings.mode === 'audio') {
    throw new Error('Audio-only export is not supported by the native exporter. Choose a video export format instead.')
  }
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
  await assertShadowPiecesPresent(payload.projectJson, payload.mediaFiles, {
    fromFrame: payload.fromFrame,
    toFrame: payload.toFrame,
  })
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
    ...(clientSettings.noEditList ? { noEditList: true } : {}),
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
