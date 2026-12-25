import type { AudioEqSettings } from '@/types/audio'
import type { ItemKeyframes } from '@/types/keyframe'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem, TimelineTrack, VideoItem, AudioItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { isItemEnabled } from '@/shared/utils/media-utils'
import { getMediaFileById, getMediaMetadataById } from '../deps/media-library'
import type { ClientExportSettings, ClientRenderResult, RenderProgress } from '../deps/renderer'
import { normalizeVideoCodec } from '../deps/renderer'
import { isExportSubtitleItem } from './export-subtitles'

function needsSourceStages(item: TimelineItem): boolean {
  if (item.type !== 'video') return false
  const video = item as VideoItem & {
    stabilization?: { enabled?: boolean }
    inputColor?: string
    look?: { intensity?: number }
    motionBlur?: unknown
  }
  return Boolean(
    video.stabilization?.enabled ||
      (video.inputColor && video.inputColor !== 'none') ||
      (video.look && (video.look.intensity ?? 0) > 0) ||
      video.motionBlur !== undefined,
  )
}

type SmartCopyReason =
  | 'eligible'
  | 'disabled'
  | 'not-video'
  | 'range'
  | 'timeline-layout'
  | 'source-unavailable'
  | 'trimmed-or-retimed'
  | 'shadow-pieces'
  | 'visual-processing'
  | 'audio-processing'
  | 'project-mismatch'
  | 'format-mismatch'
  | 'color-managed'

export interface SmartCopyAssessment {
  eligible: boolean
  reason: SmartCopyReason
  mediaId?: string
  source?: MediaMetadata
}

export interface SmartCopyContext {
  settings: ClientExportSettings
  tracks: TimelineTrack[]
  items: TimelineItem[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
  fps: number
  width: number
  height: number
  inPoint: number | null
  outPoint: number | null
  busAudioEq?: AudioEqSettings
  masterBusDb?: number
  source?: MediaMetadata
  /** The project renders through its colour pipeline (view transform), which a copied stream lacks. */
  colorManaged: boolean
}

function nearlyEqual(a: number | undefined, b: number, tolerance = 0.01): boolean {
  return a === undefined || Math.abs(a - b) <= tolerance
}

function hasNonZeroField<T extends object>(value: T, fields: Array<keyof T>): boolean {
  return fields.some((field) => {
    const current = value[field]
    return typeof current === 'number' && current !== 0
  })
}

function hasEnabledField<T extends object>(value: T, fields: Array<keyof T>): boolean {
  return fields.some((field) => value[field] === true)
}

interface TrackAudioDspLike {
  bypass?: boolean
  voiceIsolation?: { enabled?: boolean; amount?: number }
  noiseGate?: { enabled?: boolean }
  deEsser?: { enabled?: boolean }
  parametricEq?: { enabled?: boolean }
  compressor?: { enabled?: boolean }
  loudnessNormalizer?: { enabled?: boolean }
  limiter?: { enabled?: boolean }
}

interface TrackAudioPluginSlotLike {
  enabled?: boolean
  bypassed?: boolean
}

function hasActiveTrackDsp(raw: TrackAudioDspLike | undefined): boolean {
  if (!raw || raw.bypass === true) return false
  if (raw.voiceIsolation?.enabled && (raw.voiceIsolation.amount ?? 1) > 0) return true
  return Boolean(
    raw.noiseGate?.enabled ||
      raw.deEsser?.enabled ||
      raw.parametricEq?.enabled ||
      raw.compressor?.enabled ||
      raw.loudnessNormalizer?.enabled ||
      raw.limiter?.enabled,
  )
}

function hasActiveTrackPlugins(plugins: readonly TrackAudioPluginSlotLike[] | undefined): boolean {
  if (!plugins?.length) return false
  return plugins.some((slot) => slot.bypassed !== true && slot.enabled !== false)
}

/** Pan, a submix route, a send, DSP/plugins, or an automation lane: the mixer changes the track's sound. */
export function hasTrackMixRouting(track: TimelineTrack): boolean {
  const extended = track as TimelineTrack & {
    dsp?: TrackAudioDspLike
    audioDsp?: TrackAudioDspLike
    plugins?: readonly TrackAudioPluginSlotLike[]
    pluginInserts?: readonly TrackAudioPluginSlotLike[]
  }
  return (
    (track.pan ?? 0) !== 0 ||
    track.outputBusId !== undefined ||
    (track.sends?.length ?? 0) > 0 ||
    (track.automation?.volume?.length ?? 0) > 0 ||
    (track.automation?.pan?.length ?? 0) > 0 ||
    hasActiveTrackDsp(extended.dsp) ||
    hasActiveTrackDsp(extended.audioDsp) ||
    hasActiveTrackPlugins(extended.plugins) ||
    hasActiveTrackPlugins(extended.pluginInserts)
  )
}

function hasEqProcessing(eq: AudioEqSettings | undefined): boolean {
  if (!eq) return false
  return (
    hasNonZeroField(eq, ['outputGainDb', 'midGainDb']) ||
    hasEnabledField(eq, [
      'band1Enabled',
      'lowCutEnabled',
      'lowEnabled',
      'lowMidEnabled',
      'highMidEnabled',
      'highEnabled',
      'band6Enabled',
      'highCutEnabled',
    ])
  )
}

function hasItemAudioProcessing(item: VideoItem | AudioItem): boolean {
  return (
    hasNonZeroField(item, [
      'volume',
      'audioFadeIn',
      'audioFadeOut',
      'audioPitchSemitones',
      'audioPitchCents',
      'audioEqOutputGainDb',
      'audioEqLowGainDb',
      'audioEqLowMidGainDb',
      'audioEqMidGainDb',
      'audioEqHighMidGainDb',
      'audioEqHighGainDb',
    ]) ||
    hasEnabledField(item, [
      'audioEqBand1Enabled',
      'audioEqLowCutEnabled',
      'audioEqLowEnabled',
      'audioEqLowMidEnabled',
      'audioEqHighMidEnabled',
      'audioEqHighEnabled',
      'audioEqBand6Enabled',
      'audioEqHighCutEnabled',
    ]) ||
    (item.audioChannelMap?.length ?? 0) > 0
  )
}

function hasEntries(entries: readonly unknown[] | undefined): boolean {
  return Boolean(entries?.length)
}

function hasEnabledTranscriptCaptions(item: VideoItem): boolean {
  return item.transcriptCaptions?.enabled === true
}

function hasActiveLayerStyles(item: VideoItem): boolean {
  return Boolean(item.layerStyles?.some((style) => style.enabled !== false))
}

function hasActive3dTransform(item: VideoItem): boolean {
  const extended = item as VideoItem & {
    is3d?: boolean
    transform3d?: {
      is3d?: boolean
      position?: [number, number, number]
      rotation?: [number, number, number]
      scale?: [number, number, number]
    } | null
  }
  if (extended.is3d === true) return true
  if (extended.transform3d && extended.transform3d.is3d !== false) return true
  return false
}

function hasItemMasks(item: VideoItem): boolean {
  const extended = item as VideoItem & {
    masks?: readonly unknown[]
    isMask?: boolean
    pathVertices?: readonly unknown[]
  }
  return Boolean(
    extended.isMask ||
      (extended.masks?.length ?? 0) > 0 ||
      (extended.pathVertices?.length ?? 0) > 0,
  )
}

function hasVisualProcessing(item: VideoItem, width: number, height: number): boolean {
  const transform = {
    x: 0,
    y: 0,
    width,
    height,
    rotation: 0,
    opacity: 1,
    cornerRadius: 0,
    flipHorizontal: false,
    flipVertical: false,
    ...item.transform,
  }
  const transformChanged = [
    nearlyEqual(transform.x, 0),
    nearlyEqual(transform.y, 0),
    nearlyEqual(transform.width, width, 0.5),
    nearlyEqual(transform.height, height, 0.5),
    nearlyEqual(transform.rotation, 0),
    nearlyEqual(transform.opacity, 1),
    nearlyEqual(transform.cornerRadius, 0),
  ].some((matchesDefault) => !matchesDefault)
  const flagsChanged = [
    transform.flipHorizontal,
    transform.flipVertical,
    item.crop,
    item.cornerPin,
    item.trackMatte,
    hasActiveLayerStyles(item),
    hasItemMasks(item),
    hasActive3dTransform(item),
    hasEnabledTranscriptCaptions(item),
    needsSourceStages(item),
  ].some(Boolean)
  const collectionsChanged = [
    hasEntries(item.effects),
    hasEntries(item.motionModifiers),
    hasEntries(item.motionLayers),
  ].some(Boolean)
  return [
    transformChanged,
    flagsChanged,
    collectionsChanged,
    hasNonZeroField(item, ['fadeIn', 'fadeOut']),
    ![undefined, 'normal'].includes(item.blendMode),
  ].some(Boolean)
}

function containerFromSource(source: MediaMetadata): ClientExportSettings['container'] | null {
  const extension = source.fileName.split('.').pop()?.toLowerCase()
  if (extension === 'mp4' || extension === 'mov' || extension === 'webm' || extension === 'mkv') {
    return extension
  }
  if (source.mimeType.includes('webm')) return 'webm'
  if (source.mimeType.includes('matroska')) return 'mkv'
  if (source.mimeType.includes('quicktime')) return 'mov'
  if (source.mimeType.includes('mp4')) return 'mp4'
  return null
}

function sameSourceTiming(video: VideoItem, audio: AudioItem): boolean {
  return [
    video.mediaId === audio.mediaId,
    video.from === audio.from,
    video.durationInFrames === audio.durationInFrames,
    (video.sourceStart ?? 0) === (audio.sourceStart ?? 0),
    video.sourceEnd === audio.sourceEnd,
    video.linkedGroupId !== undefined,
    video.linkedGroupId === audio.linkedGroupId,
  ].every(Boolean)
}

interface SmartCopyCandidate {
  video: VideoItem
  audio?: AudioItem
}

function getSmartCopyCandidate(
  items: TimelineItem[],
  subtitleMode: ClientExportSettings['subtitleMode'],
): SmartCopyCandidate | null {
  // A copied stream has no captions, and only a render writes a sidecar: subtitle items are skipped only when the
  // export neither burns nor writes them. Any other item is a layer the copy would drop.
  const layers = subtitleMode === 'off' ? items.filter((item) => !isExportSubtitleItem(item)) : items
  const videos = layers.filter((item): item is VideoItem => item.type === 'video')
  const audios = layers.filter((item): item is AudioItem => item.type === 'audio')
  if (videos.length !== 1 || audios.length > 1 || layers.length !== 1 + audios.length) return null
  const video = videos[0]!
  const audio = audios[0]
  if (!isItemEnabled(video) || (audio && !isItemEnabled(audio))) return null
  if (audio && !sameSourceTiming(video, audio)) return null
  return { video, audio }
}

function shadowPiecesCopyRefusal(video: VideoItem): SmartCopyReason | null {
  return (video.shadowRemoval?.pieces.length ?? 0) > 0 ? 'shadow-pieces' : null
}

function fullSourceFrameCount(video: VideoItem, source: MediaMetadata): number {
  return video.sourceDuration ?? Math.round(source.duration * source.fps)
}

function sourceCopyRefusal(
  video: VideoItem,
  source: MediaMetadata,
  projectFps: number,
): SmartCopyReason | null {
  const shadowPieces = shadowPiecesCopyRefusal(video)
  if (shadowPieces) return shadowPieces
  const fullSourceFrames = fullSourceFrameCount(video, source)
  const expectedTimelineFrames = Math.round((fullSourceFrames * projectFps) / source.fps)
  const unchanged = [
    video.from === 0,
    (video.sourceStart ?? 0) === 0,
    Math.abs((video.sourceEnd ?? fullSourceFrames) - fullSourceFrames) <= 1,
    (video.trimStart ?? 0) === 0,
    (video.trimEnd ?? 0) === 0,
    (video.speed ?? 1) === 1,
    video.speedCurve === undefined,
    video.isReversed !== true,
    Math.abs(video.durationInFrames - expectedTimelineFrames) <= 1,
  ].every(Boolean)
  return unchanged ? null : 'trimmed-or-retimed'
}

interface CandidateTracks {
  video: TimelineTrack
  audio?: TimelineTrack
}

function getActiveCandidateTracks(
  tracks: TimelineTrack[],
  candidate: SmartCopyCandidate,
): CandidateTracks | null {
  const videoTrack = tracks.find((track) => track.id === candidate.video.trackId)
  const audioTrack = candidate.audio
    ? tracks.find((track) => track.id === candidate.audio?.trackId)
    : undefined
  if (!videoTrack?.visible || videoTrack.muted) return null
  if (candidate.audio && (!audioTrack || audioTrack.muted)) return null
  return { video: videoTrack, audio: audioTrack }
}

function hasTimelineVisualProcessing(context: SmartCopyContext, video: VideoItem): boolean {
  return (
    [context.transitions, context.keyframes].some((entries) => entries.length > 0) ||
    hasVisualProcessing(video, context.width, context.height)
  )
}

function hasTimelineAudioProcessing(
  context: SmartCopyContext,
  candidate: SmartCopyCandidate,
  tracks: CandidateTracks,
): boolean {
  const itemProcessing = [candidate.video, candidate.audio]
    .filter((item): item is VideoItem | AudioItem => item !== undefined)
    .some(hasItemAudioProcessing)
  const trackProcessing = [tracks.video, tracks.audio]
    .filter((track): track is TimelineTrack => track !== undefined)
    .some(
      (track) => (track.volume ?? 0) !== 0 || hasEqProcessing(track.audioEq) || hasTrackMixRouting(track),
    )
  return (
    candidate.video.embeddedAudioMuted === true ||
    itemProcessing ||
    trackProcessing ||
    (context.masterBusDb ?? 0) !== 0 ||
    hasEqProcessing(context.busAudioEq)
  )
}

function projectMatchesSource(context: SmartCopyContext, source: MediaMetadata): boolean {
  return [
    source.width === context.width,
    source.height === context.height,
    Math.abs(source.fps - context.fps) <= 0.01,
    context.settings.resolution.width === source.width,
    context.settings.resolution.height === source.height,
  ].every(Boolean)
}

function outputMatchesSource(context: SmartCopyContext, source: MediaMetadata): boolean {
  const requestedCodec =
    context.settings.codec === 'avc'
      ? 'h264'
      : context.settings.codec === 'hevc'
        ? 'h265'
        : context.settings.codec
  return [
    normalizeVideoCodec(source.codec) === requestedCodec,
    containerFromSource(source) === context.settings.container,
  ].every(Boolean)
}

export function assessSmartCopyEligibility(context: SmartCopyContext): SmartCopyAssessment {
  if (context.settings.smartCopy === false) return { eligible: false, reason: 'disabled' }
  if (context.settings.mode !== 'video') return { eligible: false, reason: 'not-video' }
  if (context.inPoint !== null || context.outPoint !== null) {
    return { eligible: false, reason: 'range' }
  }
  if (context.colorManaged) return { eligible: false, reason: 'color-managed' }

  const candidate = getSmartCopyCandidate(context.items, context.settings.subtitleMode)
  if (!candidate) {
    return { eligible: false, reason: 'timeline-layout' }
  }

  const source = context.source ?? getMediaMetadataById(candidate.video.mediaId)
  if (!source || !source.mimeType.startsWith('video/')) {
    return { eligible: false, reason: 'source-unavailable', mediaId: candidate.video.mediaId }
  }

  const refusal = sourceCopyRefusal(candidate.video, source, context.fps)
  if (refusal) {
    return { eligible: false, reason: refusal, mediaId: candidate.video.mediaId, source }
  }

  const candidateTracks = getActiveCandidateTracks(context.tracks, candidate)
  if (!candidateTracks) {
    return { eligible: false, reason: 'audio-processing', mediaId: candidate.video.mediaId, source }
  }

  if (hasTimelineVisualProcessing(context, candidate.video)) {
    return {
      eligible: false,
      reason: 'visual-processing',
      mediaId: candidate.video.mediaId,
      source,
    }
  }

  if (hasTimelineAudioProcessing(context, candidate, candidateTracks)) {
    return { eligible: false, reason: 'audio-processing', mediaId: candidate.video.mediaId, source }
  }

  if (!projectMatchesSource(context, source)) {
    return { eligible: false, reason: 'project-mismatch', mediaId: candidate.video.mediaId, source }
  }

  if (!outputMatchesSource(context, source)) {
    return { eligible: false, reason: 'format-mismatch', mediaId: candidate.video.mediaId, source }
  }

  return { eligible: true, reason: 'eligible', mediaId: candidate.video.mediaId, source }
}

function throwIfAborted(signal: AbortSignal): void {
  if (signal.aborted) throw new DOMException('Export cancelled', 'AbortError')
}

export async function trySmartCopyExport(
  context: SmartCopyContext,
  signal: AbortSignal,
  onProgress: (progress: RenderProgress) => void,
): Promise<{ assessment: SmartCopyAssessment; result?: ClientRenderResult }> {
  const assessment = assessSmartCopyEligibility(context)
  if (!assessment.eligible || !assessment.mediaId || !assessment.source) return { assessment }

  throwIfAborted(signal)
  onProgress({ phase: 'preparing', progress: 25, message: 'Checking source for smart copy…' })
  const blob = await getMediaFileById(assessment.mediaId)
  throwIfAborted(signal)
  if (!blob) {
    return {
      assessment: { ...assessment, eligible: false, reason: 'source-unavailable' },
    }
  }

  onProgress({
    phase: 'finalizing',
    progress: 100,
    message: 'Copied original media without re-encoding',
  })
  return {
    assessment,
    result: {
      blob,
      mimeType: blob.type || assessment.source.mimeType,
      duration: assessment.source.duration,
      fileSize: blob.size,
    },
  }
}
