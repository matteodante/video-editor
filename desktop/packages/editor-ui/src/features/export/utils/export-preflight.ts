import type { ExportCapabilities, MissingExtensionFile } from '@editor/host-bridge'
import { getEditorExtensions } from '@/extensions'
import { i18n } from '@/i18n'
import type { CompositionInputProps, ExtendedExportSettings } from '@/types/export'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { framesToSeconds } from '@/shared/utils/time-utils'
import { isGifUrl, isItemEnabled, isWebpUrl } from '@/shared/utils/media-utils'
import {
  collectExportedMissingExtensionFiles,
  type ExportMissingFilesScope,
} from '@/shared/utils/missing-extension-files'
import { ensureAudioEncoderSupport } from '@/shared/media/audio-encoder-support'
import type { ClientCodec, ClientExportSettings, ClientVideoContainer } from '../deps/renderer'
import {
  getPreferredContainerForCodec,
  getSupportedCodecs,
  isNativeAudioCodecSupported,
  mapNativeCapabilitiesToClientCodecs,
  mapToClientSettings,
  selectFallbackVideoCodec,
  validateSettings,
  getDefaultAudioCodec,
  estimateFileSize,
} from '../deps/renderer'
import { mapRequestedClientSettings } from '../deps/renderer'
import { isImageSequenceCodec, resolveDeliveryAudioCodec } from './alpha-delivery'
import type { SmartCopyAssessment } from './smart-copy'

export type ExportPreflightSeverity = 'ok' | 'info' | 'warning' | 'error'

export interface ExportPreflightCheck {
  id: string
  severity: ExportPreflightSeverity
  titleKey: string
  detailKey: string
  fixKey?: string
  titleParams?: Record<string, unknown>
  detailParams?: Record<string, unknown>
  fixParams?: Record<string, unknown>
}

export interface AssessExportPreflightOptions {
  settings: ExtendedExportSettings
  fps: number
  composition: CompositionInputProps
  durationFrames: number
  exportRange?: { readonly fromFrame: number; readonly toFrame: number }
  supportedVideoCodecs?: ClientCodec[]
  workerAvailable?: boolean
  offlineAudioContextAvailable?: boolean
  audioEncoderSupported?: boolean
  brokenMediaIds?: string[]
  items?: readonly TimelineItem[]
  compositions?: readonly ExportMissingFilesScope[]
  missingFilesOf?: (item: unknown) => readonly MissingExtensionFile[]
  smartCopyAssessment?: SmartCopyAssessment
  deliveryCodec?: string
}

export interface ExportPreflightResult {
  canExport: boolean
  checks: ExportPreflightCheck[]
  resolvedSettings?: ClientExportSettings
  predictedRenderPath: 'smart-copy' | 'worker' | 'main-thread'
  estimatedDurationSeconds: number
  estimatedFileSizeBytes?: number
}

function hasAnimatedImage(tracks: TimelineTrack[]): boolean {
  for (const track of tracks) {
    for (const item of track.items ?? []) {
      if (!isItemEnabled(item) || item.type !== 'image') continue
      const label = item.label.toLowerCase()
      if (
        isGifUrl(item.src) ||
        isWebpUrl(item.src) ||
        label.endsWith('.gif') ||
        label.endsWith('.webp')
      ) {
        return true
      }
    }
  }
  return false
}

function hasAudibleItem(tracks: TimelineTrack[]): boolean {
  for (const track of tracks) {
    if (track.muted) continue
    for (const item of track.items ?? []) {
      if (!isItemEnabled(item)) continue
      if (
        (item.type === 'audio' || item.type === 'video') &&
        (!('muted' in item) || item.muted !== true)
      ) {
        return true
      }
    }
  }
  return false
}

function collectReachableItems(
  tracks: TimelineTrack[],
  extraItems: readonly TimelineItem[] = [],
  compositions: readonly { readonly id: string; readonly items: readonly TimelineItem[] }[] = [],
): TimelineItem[] {
  const seenItemIds = new Set<string>()
  const rootItems: TimelineItem[] = []
  for (const item of [...tracks.flatMap((track) => track.items ?? []), ...extraItems]) {
    if (!isItemEnabled(item) || seenItemIds.has(item.id)) continue
    seenItemIds.add(item.id)
    rootItems.push(item)
  }
  if (compositions.length === 0) return rootItems
  const compById = new Map(compositions.map((comp) => [comp.id, comp]))
  const collected: TimelineItem[] = []
  const visited = new Set<string>()
  const walk = (items: readonly TimelineItem[]) => {
    for (const item of items) {
      if (!isItemEnabled(item)) continue
      collected.push(item)
      if (item.type === 'composition' && item.compositionId && !visited.has(item.compositionId)) {
        visited.add(item.compositionId)
        const nested = compById.get(item.compositionId)
        if (nested) walk(nested.items)
      }
    }
  }
  walk(rootItems)
  return collected
}

function collectTimelineMediaIds(items: readonly TimelineItem[]): Set<string> {
  const mediaIds = new Set<string>()
  for (const item of items) {
    if ('mediaId' in item && item.mediaId) {
      mediaIds.add(item.mediaId)
    }
  }
  return mediaIds
}

function formatEstimatedBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

function describeCodec(codec: ClientCodec): string {
  switch (codec) {
    case 'avc':
      return 'H.264'
    case 'hevc':
      return 'H.265/HEVC'
    case 'vp8':
      return 'VP8'
    case 'vp9':
      return 'VP9'
    case 'av1':
      return 'AV1'
  }
}

async function resolveSettingsForPreflight(
  settings: ExtendedExportSettings,
  fps: number,
  supportedVideoCodecs?: ClientCodec[],
  nativeCapabilities?: ExportCapabilities | null,
  deliveryCodec?: string,
): Promise<{
  clientSettings?: ClientExportSettings
  codecFallback?: ClientCodec
  error?: string
  supportedVideoCodecs?: ClientCodec[]
}> {
  const exportMode = settings.mode
  if (exportMode === 'audio') {
    return {
      error: i18n.t('export.preflight.errors.audioOnlyUnsupported'),
    }
  }

  const clientSettings = mapToClientSettings(settings, fps)
  clientSettings.mode = exportMode
  clientSettings.subtitleMode = settings.subtitleMode ?? 'burn'

  if (deliveryCodec) {
    const normalized = deliveryCodec.trim().toLowerCase()
    if (
      nativeCapabilities &&
      !nativeCapabilities.codecs.some((c) => c.trim().toLowerCase() === normalized)
    ) {
      return {
        error: i18n.t('export.preflight.errors.deliveryCodecUnsupported', { codec: deliveryCodec }),
      }
    }
    if (clientSettings.resolution.width <= 0 || clientSettings.resolution.height <= 0) {
      return { error: i18n.t('export.preflight.errors.invalidResolution') }
    }
    if (clientSettings.fps <= 0 || clientSettings.fps > 120) {
      return { error: i18n.t('export.preflight.errors.invalidFps') }
    }
    return { clientSettings }
  }

  if (settings.videoContainer) {
    clientSettings.container = settings.videoContainer
  }

  const validation = validateSettings(clientSettings)
  if (!validation.valid) return { error: validation.error }

  const codecs =
    supportedVideoCodecs ??
    (nativeCapabilities
      ? mapNativeCapabilitiesToClientCodecs(nativeCapabilities.codecs)
      : await getSupportedCodecs({
          width: clientSettings.resolution.width,
          height: clientSettings.resolution.height,
          bitrate: clientSettings.videoBitrate,
        }))

  if (codecs.includes(clientSettings.codec)) {
    return { clientSettings, supportedVideoCodecs: codecs }
  }

  const containerFallback = selectFallbackVideoCodec(
    codecs,
    clientSettings.container as ClientVideoContainer,
  )

  if (containerFallback) {
    clientSettings.codec = containerFallback
    const postFallbackValidation = validateSettings(clientSettings)
    return postFallbackValidation.valid
      ? { clientSettings, codecFallback: containerFallback, supportedVideoCodecs: codecs }
      : { error: postFallbackValidation.error, supportedVideoCodecs: codecs }
  }

  if (settings.videoContainer) {
    return {
      error: i18n.t('export.preflight.errors.containerUnsupported', {
        container: settings.videoContainer.toUpperCase(),
      }),
      supportedVideoCodecs: codecs,
    }
  }

  const fallbackCodec = selectFallbackVideoCodec(codecs)
  if (!fallbackCodec) {
    return {
      error: i18n.t('export.preflight.errors.noSupportedVideoCodecs'),
      supportedVideoCodecs: codecs,
    }
  }

  clientSettings.codec = fallbackCodec
  clientSettings.container = getPreferredContainerForCodec(fallbackCodec)
  const postFallbackValidation = validateSettings(clientSettings)
  return postFallbackValidation.valid
    ? { clientSettings, codecFallback: fallbackCodec, supportedVideoCodecs: codecs }
    : { error: postFallbackValidation.error, supportedVideoCodecs: codecs }
}

async function assessVideoAudioCodec(
  clientSettings: ClientExportSettings,
  tracks: TimelineTrack[],
  audioEncoderSupported?: boolean,
  nativeCapabilities?: ExportCapabilities | null,
  deliveryCodec?: string,
): Promise<ExportPreflightCheck | null> {
  if (clientSettings.mode !== 'video' || !hasAudibleItem(tracks)) return null

  if (deliveryCodec) {
    const resolvedAudio = resolveDeliveryAudioCodec(deliveryCodec, 'aac')
    if (resolvedAudio === 'none' || isImageSequenceCodec(deliveryCodec)) {
      return {
        id: 'audio-codec-supported',
        severity: 'ok',
        titleKey: 'export.preflight.checks.audio-codec-supported.title',
        detailKey: 'export.preflight.checks.audio-codec-supported.detail',
        detailParams: {
          codec: resolvedAudio.toUpperCase(),
          container: deliveryCodec.toUpperCase(),
        },
      }
    }
    const isSupported =
      audioEncoderSupported ??
      (nativeCapabilities
        ? nativeCapabilities.audioCodecs.some(
            (c) => c.trim().toLowerCase() === resolvedAudio.toLowerCase(),
          )
        : true)
    const detailParams = {
      codec: resolvedAudio.toUpperCase(),
      container: deliveryCodec.toUpperCase(),
    }
    return isSupported
      ? {
          id: 'audio-codec-supported',
          severity: 'ok',
          titleKey: 'export.preflight.checks.audio-codec-supported.title',
          detailKey: 'export.preflight.checks.audio-codec-supported.detail',
          detailParams,
        }
      : {
          id: 'audio-codec-unavailable',
          severity: 'error',
          titleKey: 'export.preflight.checks.audio-codec-unavailable.title',
          detailKey: 'export.preflight.checks.audio-codec-unavailable.detail',
          detailParams,
          fixKey: 'export.preflight.checks.audio-codec-unavailable.fix',
        }
  }

  const audioCodec = getDefaultAudioCodec(clientSettings.container)
  const isSupported =
    audioEncoderSupported ??
    (nativeCapabilities
      ? isNativeAudioCodecSupported(audioCodec, nativeCapabilities.audioCodecs)
      : await ensureAudioEncoderSupport(audioCodec, {
          bitrate: clientSettings.audioBitrate ?? 192_000,
          numberOfChannels: 2,
          sampleRate: 48_000,
        }))
  const detailParams = {
    codec: audioCodec.toUpperCase(),
    container: clientSettings.container.toUpperCase(),
  }

  return isSupported
    ? {
        id: 'audio-codec-supported',
        severity: 'ok',
        titleKey: 'export.preflight.checks.audio-codec-supported.title',
        detailKey: 'export.preflight.checks.audio-codec-supported.detail',
        detailParams,
      }
    : {
        id: 'audio-codec-unavailable',
        severity: 'error',
        titleKey: 'export.preflight.checks.audio-codec-unavailable.title',
        detailKey: 'export.preflight.checks.audio-codec-unavailable.detail',
        detailParams,
        fixKey: 'export.preflight.checks.audio-codec-unavailable.fix',
      }
}

type ResolvedPreflightSettings = Awaited<ReturnType<typeof resolveSettingsForPreflight>>

async function resolveSettingsForAssessment(
  settings: ExtendedExportSettings,
  fps: number,
  supportedVideoCodecs: ClientCodec[] | undefined,
  smartCopyActive: boolean,
  nativeCapabilities: ExportCapabilities | null,
  deliveryCodec?: string,
): Promise<ResolvedPreflightSettings> {
  if (settings.mode === 'audio') {
    return resolveSettingsForPreflight(
      settings,
      fps,
      supportedVideoCodecs,
      nativeCapabilities,
      deliveryCodec,
    )
  }
  if (smartCopyActive) {
    return { clientSettings: mapRequestedClientSettings(settings, fps).clientSettings }
  }
  return resolveSettingsForPreflight(
    settings,
    fps,
    supportedVideoCodecs,
    nativeCapabilities,
    deliveryCodec,
  )
}

function appendFormatReadinessCheck(
  checks: ExportPreflightCheck[],
  resolved: ResolvedPreflightSettings & { clientSettings: ClientExportSettings },
  smartCopyActive: boolean,
): void {
  if (smartCopyActive) {
    checks.push({
      id: 'smart-copy-ready',
      severity: 'ok',
      titleKey: 'export.preflight.checks.smart-copy-ready.title',
      detailKey: 'export.preflight.checks.smart-copy-ready.detail',
    })
    return
  }

  if (resolved.codecFallback) {
    checks.push({
      id: 'video-codec-fallback',
      severity: 'warning',
      titleKey: 'export.preflight.checks.video-codec-fallback.title',
      detailKey: 'export.preflight.checks.video-codec-fallback.detail',
      detailParams: {
        codec: describeCodec(resolved.codecFallback),
        container: resolved.clientSettings.container.toUpperCase(),
      },
      fixKey: 'export.preflight.checks.video-codec-fallback.fix',
    })
    return
  }

  checks.push({
    id: 'video-codec-supported',
    severity: 'ok',
    titleKey: 'export.preflight.checks.video-codec-supported.title',
    detailKey: 'export.preflight.checks.video-codec-supported.detail',
    detailParams: {
      codec: describeCodec(resolved.clientSettings.codec),
      container: resolved.clientSettings.container.toUpperCase(),
    },
  })
}

function appendRenderPathCheck(options: {
  checks: ExportPreflightCheck[]
  smartCopyActive: boolean
  nativeExportAvailable: boolean
  workerAvailable: boolean
  settings: ClientExportSettings
  tracks: TimelineTrack[]
  offlineAudioContextAvailable: boolean
}): ExportPreflightResult['predictedRenderPath'] {
  if (options.smartCopyActive) return 'smart-copy'

  if (options.nativeExportAvailable) {
    options.checks.push({
      id: 'worker-export-ready',
      severity: 'ok',
      titleKey: 'export.preflight.checks.worker-export-ready.title',
      detailKey: 'export.preflight.checks.worker-export-ready.detail',
    })
    return 'worker'
  }

  if (!options.workerAvailable) {
    options.checks.push({
      id: 'worker-unavailable-fallback',
      severity: 'info',
      titleKey: 'export.preflight.checks.worker-unavailable-fallback.title',
      detailKey: 'export.preflight.checks.worker-unavailable-fallback.detail',
      fixKey: 'export.preflight.checks.worker-unavailable-fallback.fix',
    })
    return 'main-thread'
  }

  if (options.settings.mode === 'video' && hasAnimatedImage(options.tracks)) {
    options.checks.push({
      id: 'worker-animated-image-fallback',
      severity: 'warning',
      titleKey: 'export.preflight.checks.worker-animated-image-fallback.title',
      detailKey: 'export.preflight.checks.worker-animated-image-fallback.detail',
      fixKey: 'export.preflight.checks.worker-animated-image-fallback.fix',
    })
    return 'main-thread'
  }

  if (hasAudibleItem(options.tracks) && !options.offlineAudioContextAvailable) {
    options.checks.push({
      id: 'worker-audio-context-fallback',
      severity: 'info',
      titleKey: 'export.preflight.checks.worker-audio-context-fallback.title',
      detailKey: 'export.preflight.checks.worker-audio-context-fallback.detail',
    })
    return 'main-thread'
  }

  options.checks.push({
    id: 'worker-export-ready',
    severity: 'ok',
    titleKey: 'export.preflight.checks.worker-export-ready.title',
    detailKey: 'export.preflight.checks.worker-export-ready.detail',
  })
  return 'worker'
}

function getEstimatedFileSize(
  settings: ClientExportSettings,
  durationSeconds: number,
  smartCopyAssessment: SmartCopyAssessment | undefined,
  smartCopyActive: boolean,
): number {
  if (smartCopyActive && smartCopyAssessment?.source) {
    return smartCopyAssessment.source.fileSize
  }
  return estimateFileSize(settings, Math.max(0, durationSeconds))
}

export async function assessExportPreflight({
  settings,
  fps,
  composition,
  durationFrames,
  exportRange,
  supportedVideoCodecs,
  workerAvailable = typeof Worker !== 'undefined',
  offlineAudioContextAvailable = typeof OfflineAudioContext !== 'undefined',
  audioEncoderSupported,
  brokenMediaIds = [],
  items = [],
  compositions = [],
  missingFilesOf = getEditorExtensions().missingFilesOf,
  smartCopyAssessment,
  deliveryCodec,
}: AssessExportPreflightOptions): Promise<ExportPreflightResult> {
  const checks: ExportPreflightCheck[] = []
  const estimatedDurationSeconds = framesToSeconds(durationFrames, fps)
  const smartCopyActive =
    settings.mode !== 'audio' &&
    !deliveryCodec &&
    settings.smartCopy !== false &&
    smartCopyAssessment?.eligible === true
  const exportBridge = typeof window !== 'undefined' ? window.editorHost?.export : undefined
  const nativeCapabilities = exportBridge
    ? await exportBridge.capabilities().catch(() => null)
    : null
  const resolved = await resolveSettingsForAssessment(
    settings,
    fps,
    supportedVideoCodecs,
    smartCopyActive,
    nativeCapabilities,
    deliveryCodec,
  )
  const tracks = composition.tracks ?? []
  const reachableItems = collectReachableItems(tracks, items, compositions)
  const referencedMediaIds = collectTimelineMediaIds(reachableItems)
  const brokenReferencedCount = brokenMediaIds.filter((mediaId) =>
    referencedMediaIds.has(mediaId),
  ).length
  const rangeFrom = Math.max(0, Math.round(exportRange?.fromFrame ?? 0))
  const rangeTo = Math.max(
    rangeFrom,
    Math.round(exportRange?.toFrame ?? Math.max(0, durationFrames)),
  )
  const missingExtensionFiles = collectExportedMissingExtensionFiles({
    tracks,
    items,
    keyframes: composition.keyframes,
    fps,
    fromFrame: rangeFrom,
    toFrame: rangeTo,
    compositions,
    missingFilesOf,
  })

  if (durationFrames <= 0) {
    checks.push({
      id: 'empty-range',
      severity: 'error',
      titleKey: 'export.preflight.checks.empty-range.title',
      detailKey: 'export.preflight.checks.empty-range.detail',
      fixKey: 'export.preflight.checks.empty-range.fix',
    })
  } else {
    checks.push({
      id: 'export-range-ready',
      severity: 'ok',
      titleKey: 'export.preflight.checks.export-range-ready.title',
      detailKey: 'export.preflight.checks.export-range-ready.detail',
      detailParams: {
        frames: durationFrames.toLocaleString(),
        seconds: estimatedDurationSeconds.toFixed(1),
      },
    })
  }

  if (brokenReferencedCount > 0) {
    checks.push({
      id: 'missing-media-blocks-export',
      severity: 'error',
      titleKey: 'export.preflight.checks.missing-media-blocks-export.title',
      detailKey: 'export.preflight.checks.missing-media-blocks-export.detail',
      detailParams: { count: brokenReferencedCount },
      fixKey: 'export.preflight.checks.missing-media-blocks-export.fix',
    })
  }

  if (missingExtensionFiles.files.length > 0) {
    const clips = missingExtensionFiles.clipNames.join(', ')
    checks.push({
      id: 'missing-extension-files-blocks-export',
      severity: 'error',
      titleKey: 'export.preflight.checks.missing-extension-files-blocks-export.title',
      detailKey: 'export.preflight.checks.missing-extension-files-blocks-export.detail',
      detailParams: { count: missingExtensionFiles.files.length, clips },
      fixKey: 'export.preflight.checks.missing-extension-files-blocks-export.fix',
      fixParams: { count: missingExtensionFiles.files.length, clips },
    })
  }

  if (!resolved.clientSettings) {
    checks.push({
      id: 'video-codec-unavailable',
      severity: 'error',
      titleKey: 'export.preflight.checks.video-codec-unavailable.title',
      detailKey: resolved.error
        ? 'export.preflight.checks.video-codec-unavailable.detailWithError'
        : 'export.preflight.checks.video-codec-unavailable.detail',
      detailParams: { error: resolved.error },
      fixKey: 'export.preflight.checks.video-codec-unavailable.fix',
    })

    return {
      canExport: false,
      checks,
      predictedRenderPath: 'main-thread',
      estimatedDurationSeconds,
    }
  }

  appendFormatReadinessCheck(
    checks,
    { ...resolved, clientSettings: resolved.clientSettings },
    smartCopyActive,
  )

  if (!smartCopyActive) {
    const audioCodecCheck = await assessVideoAudioCodec(
      resolved.clientSettings,
      tracks,
      audioEncoderSupported,
      nativeCapabilities,
      deliveryCodec,
    )
    if (audioCodecCheck) checks.push(audioCodecCheck)
  }

  const predictedRenderPath = appendRenderPathCheck({
    checks,
    smartCopyActive,
    nativeExportAvailable: Boolean(exportBridge),
    workerAvailable,
    settings: resolved.clientSettings,
    tracks,
    offlineAudioContextAvailable,
  })

  const estimatedFileSizeBytes = getEstimatedFileSize(
    resolved.clientSettings,
    estimatedDurationSeconds,
    smartCopyAssessment,
    smartCopyActive,
  )

  if (estimatedFileSizeBytes >= 2 * 1024 * 1024 * 1024) {
    checks.push({
      id: 'large-file-risk',
      severity: 'warning',
      titleKey: 'export.preflight.checks.large-file-risk.title',
      detailKey: 'export.preflight.checks.large-file-risk.detail',
      detailParams: { size: formatEstimatedBytes(estimatedFileSizeBytes) },
      fixKey: 'export.preflight.checks.large-file-risk.fix',
    })
  }

  if (estimatedDurationSeconds >= 30 * 60) {
    checks.push({
      id: 'long-export-risk',
      severity: 'warning',
      titleKey: 'export.preflight.checks.long-export-risk.title',
      detailKey: 'export.preflight.checks.long-export-risk.detail',
      detailParams: { minutes: Math.round(estimatedDurationSeconds / 60) },
      fixKey: 'export.preflight.checks.long-export-risk.fix',
    })
  }

  return {
    canExport: !checks.some((check) => check.severity === 'error'),
    checks,
    resolvedSettings: resolved.clientSettings,
    predictedRenderPath,
    estimatedDurationSeconds,
    estimatedFileSizeBytes,
  }
}

export function summarizePreflightSeverity(
  checks: ExportPreflightCheck[],
): ExportPreflightSeverity {
  if (checks.some((check) => check.severity === 'error')) return 'error'
  if (checks.some((check) => check.severity === 'warning')) return 'warning'
  if (checks.some((check) => check.severity === 'info')) return 'info'
  return 'ok'
}
