import type { MediaAttribution, MediaMetadata, ThumbnailData } from '@/types/storage'
import { createLogger } from '@/shared/logging/logger'
import { mapWithConcurrency } from '@/shared/utils/async-utils'

const logger = createLogger('MediaLibraryService')

async function readMediaSourceSafe(id: string): Promise<Blob | null> {
  try {
    return await readMediaSource(id)
  } catch (error) {
    logger.warn(`readMediaSource(${id}) failed:`, error)
    return null
  }
}

function mirrorSourceToWorkspaceInBackground(
  id: string,
  blob: Blob,
  fileName: string | undefined,
): void {
  void (async () => {
    try {
      if (await hasMediaSource(id)) return
      await writeMediaSource(id, blob, fileName)
    } catch (error) {
      logger.warn(`mirrorSourceToWorkspace(${id}) failed:`, error)
    }
  })()
}

import {
  getAllMedia as getAllMediaDB,
  getAllMediaMetadata as getAllMediaMetadataDB,
  getMedia as getMediaDB,
  createMedia as createMediaDB,
  updateMedia as updateMediaDB,
  deleteMedia as deleteMediaDB,
  saveThumbnail as saveThumbnailDB,
  getThumbnailByMediaId,
  getThumbnailsByMediaIds,
  deleteThumbnailsByMediaId,
  incrementContentRef,
  decrementContentRef,
  deleteContent,
  associateMediaWithProject,
  removeMediaBatchFromProject as removeMediaBatchFromProjectDB,
  removeMediaFromProject as removeMediaFromProjectDB,
  getProjectMediaIds,
  getProjectsUsingMedia,
  getMediaForProject as getMediaForProjectDB,
  deleteTranscript,
  readAiOutput,
  saveCaptions,
  deleteCaptions,
  deleteScenes,
  hasMediaSource,
  readMediaSource,
  writeMediaSource,
  writeMediaSourceLink,
} from '@/features/media-library/deps/storage'
import {
  importFilmstripCache,
  importGifFrameCache,
  importWaveformCache,
} from '@/features/media-library/deps/timeline-services'
import { opfsService } from './opfs-service'
import { proxyService } from './proxy-service'
import { queueImportSideWork } from '@/infrastructure/side-work/import-media'
import { ensureFileHandlePermission, FileAccessError } from './file-access'
import { getLinkedFilePath, persistMediaSourceLink } from './linked-media-source'
import { enqueueBackgroundMediaWork } from './background-media-work'
import {
  getGeneratedImageDimensions,
  getThumbnailDimensions,
  persistGeneratedMediaAsset,
} from './media-asset-helpers'
import {
  validateMediaFileContent,
  getMediaType,
  getMimeType,
  isLottieMime,
} from '../utils/validation'
import type { AudioMetadata, ImageMetadata, VideoMetadata } from './media-processor-service'
import { parseLottieFileBytes } from '@/infrastructure/lottie/lottie-metadata'
import { getSharedProxyKey } from '../utils/proxy-key'
import { mediaProcessorService } from './media-processor-service'
import { generateThumbnail } from '../utils/thumbnail-generator'
import {
  needsCustomAudioDecoder,
  startPreviewAudioConform,
  startPreviewAudioStartupWarm,
  deletePreviewAudioConform,
} from '@/features/media-library/deps/composition-runtime'
export { FileAccessError } from './file-access'

const IMPORT_BACKGROUND_WARM_DELAY_MS = 600
const IMPORT_BACKGROUND_HEAVY_DELAY_MS = 2200

export interface LinkedPathSource {
  readonly path: string
  readonly name: string
  readonly size: number
  readonly lastModified: number
  readonly url: string
}

const LINKED_PATH_PROBE_CONCURRENCY = 2

interface LinkedPathProbe {
  readonly mimeType: string
  readonly metadata: VideoMetadata | AudioMetadata | ImageMetadata
  readonly thumbnail?: Blob
}

interface PlannedLinkedPath {
  readonly source: LinkedPathSource
  readonly existing?: MediaMetadata
}

function findExistingMediaForPath(
  media: readonly MediaMetadata[],
  source: LinkedPathSource,
): MediaMetadata | undefined {
  const samePath = media.find((entry) => entry.filePath === source.path)
  if (samePath) return samePath
  return media.find(
    (entry) =>
      entry.fileName === source.name &&
      entry.fileSize === source.size &&
      entry.fileLastModified === source.lastModified,
  )
}

function applyVideoProbeFields(record: MediaMetadata, metadata: VideoMetadata): void {
  record.droneModel = metadata.droneModel
  record.fps = metadata.fps
  record.codec = metadata.codec
  record.frameRateMetrics = metadata.frameRateMetrics
  record.audioCodec = metadata.audioCodec
  record.audioChannels = metadata.audioChannels
  record.audioCodecSupported = metadata.audioCodecSupported
  record.videoCodecSupported = metadata.videoCodecSupported
  record.keyframeTimestamps = metadata.keyframeTimestamps
  record.gopInterval = metadata.gopInterval
}

function probeNumber(
  metadata: VideoMetadata | AudioMetadata | ImageMetadata,
  field: 'duration' | 'width' | 'height',
): number {
  const values = metadata as Partial<Record<typeof field, number>>
  return values[field] ?? 0
}
const PAGE_URL_IMPORT_HOSTS = [
  'youtube.com',
  'www.youtube.com',
  'm.youtube.com',
  'youtu.be',
  'vimeo.com',
  'www.vimeo.com',
  'dailymotion.com',
  'www.dailymotion.com',
]

const MIME_TYPE_TO_EXTENSION: Record<string, string> = {
  'video/mp4': '.mp4',
  'video/webm': '.webm',
  'video/quicktime': '.mov',
  'video/x-matroska': '.mkv',
  'video/matroska': '.mkv',
  'video/x-msvideo': '.avi',
  'audio/mp3': '.mp3',
  'audio/mpeg': '.mp3',
  'audio/wav': '.wav',
  'audio/aac': '.aac',
  'audio/x-m4a': '.m4a',
  'audio/mp4': '.m4a',
  'audio/ogg': '.ogg',
  'image/jpeg': '.jpg',
  'image/jpg': '.jpg',
  'image/png': '.png',
  'image/gif': '.gif',
  'image/webp': '.webp',
  'image/svg+xml': '.svg',
}

function normalizeMimeType(value: string | null | undefined): string {
  return value?.split(';')[0]?.trim().toLowerCase() ?? ''
}

function isPageMimeType(mimeType: string): boolean {
  return mimeType.startsWith('text/') || mimeType === 'application/xhtml+xml'
}

function isKnownMediaPageHost(hostname: string): boolean {
  const normalized = hostname.toLowerCase()
  return PAGE_URL_IMPORT_HOSTS.some(
    (host) => normalized === host || normalized.endsWith(`.${host}`),
  )
}

function extractContentDispositionFileName(contentDisposition: string | null): string | null {
  if (!contentDisposition) return null

  const utf8Match = contentDisposition.match(/filename\*\s*=\s*UTF-8''([^;]+)/i)
  const rawUtf8Name = utf8Match?.[1]?.trim()
  if (rawUtf8Name) {
    try {
      return decodeURIComponent(rawUtf8Name.replace(/^"(.*)"$/, '$1'))
    } catch {
      return rawUtf8Name.replace(/^"(.*)"$/, '$1')
    }
  }

  const basicMatch = contentDisposition.match(/filename\s*=\s*("?)([^";]+)\1/i)
  return basicMatch?.[2]?.trim() || null
}

function extractFileNameFromUrl(input: string): string | null {
  try {
    const url = new URL(input)
    const segment = url.pathname.split('/').filter(Boolean).pop()
    if (!segment) return null
    return decodeURIComponent(segment)
  } catch {
    return null
  }
}

function inferExtensionFromMimeType(mimeType: string): string {
  return MIME_TYPE_TO_EXTENSION[mimeType] ?? ''
}

function buildImportedUrlFileName(
  requestedUrl: string,
  responseUrl: string | undefined,
  contentDisposition: string | null,
  mimeType: string,
): string {
  const fileName =
    extractContentDispositionFileName(contentDisposition) ??
    extractFileNameFromUrl(responseUrl ?? requestedUrl) ??
    extractFileNameFromUrl(requestedUrl)

  if (fileName && fileName.length > 0) {
    return fileName
  }

  const extension = inferExtensionFromMimeType(mimeType)
  return `remote-media${extension}`
}

function parseMediaImportUrl(input: string): URL {
  let parsedUrl: URL
  try {
    parsedUrl = new URL(input)
  } catch {
    throw new Error('Enter a valid http:// or https:// media URL.')
  }

  if (parsedUrl.protocol !== 'http:' && parsedUrl.protocol !== 'https:') {
    throw new Error('Only http:// and https:// media URLs are supported.')
  }

  return parsedUrl
}

function sanitizeLottieFileName(rawName: string | undefined): string {
  const cleaned = (rawName ?? '')
    .trim()
    .replace(/[/\\?%*:|"<>]/g, '')
    .replace(/\s+/g, ' ')
    .slice(0, 80)
    .trim()
  return cleaned.length > 0 ? cleaned : 'lottie-animation'
}

async function decodeAudioDurationSeconds(blob: Blob, fallbackSeconds: number): Promise<number> {
  const safeFallback = Math.max(0, fallbackSeconds)
  const Ctor =
    typeof window !== 'undefined'
      ? (window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext)
      : undefined
  if (!Ctor) return safeFallback

  const ctx = new Ctor()
  try {
    const buffer = await blob.arrayBuffer()
    const audio = await ctx.decodeAudioData(buffer)
    return audio.duration > 0 ? audio.duration : safeFallback
  } catch (error) {
    logger.warn('decodeAudioData failed; using recorder timer duration', error)
    return safeFallback
  } finally {
    void ctx.close().catch(() => {})
  }
}

type ProbedVideoMetadata = Extract<
  Awaited<ReturnType<typeof mediaProcessorService.processMedia>>['metadata'],
  { type: 'video' }
>

function resolveGeneratedThumbnailSize(
  thumbnail: Blob | undefined,
  dimensions: { width: number; height: number },
): { width: number; height: number } | undefined {
  if (!thumbnail) return undefined
  return getThumbnailDimensions(
    Math.max(1, dimensions.width || 1),
    Math.max(1, dimensions.height || 1),
    320,
  )
}

function buildGeneratedVideoMetadata(
  file: File,
  mimeType: string,
  metadata: ProbedVideoMetadata,
  options?: { fps?: number; tags?: string[] },
): MediaMetadata {
  const requestedFps = options?.fps
  const fps =
    Number.isFinite(requestedFps) && (requestedFps ?? 0) > 0 ? requestedFps! : metadata.fps
  const createdAt = Date.now()

  return {
    id: crypto.randomUUID(),
    storageType: 'workspace',
    fileName: file.name,
    fileSize: file.size,
    mimeType,
    duration: metadata.duration,
    width: metadata.width,
    height: metadata.height,
    fps,
    frameRateMetrics: metadata.frameRateMetrics,
    codec: metadata.codec,
    bitrate: metadata.bitrate ?? 0,
    audioCodec: metadata.audioCodec,
    audioChannels: metadata.audioChannels,
    audioCodecSupported: metadata.audioCodecSupported,
    videoCodecSupported: metadata.videoCodecSupported,
    keyframeTimestamps: metadata.keyframeTimestamps,
    gopInterval: metadata.gopInterval,
    tags: options?.tags ?? [],
    createdAt,
    updatedAt: createdAt,
  }
}

function relinkedPath(
  media: Pick<MediaMetadata, 'storageType' | 'fileName'>,
  file: File,
  readPath: string | undefined,
): string | undefined {
  if (media.storageType === 'path') {
    if (!readPath) {
      throw new FileAccessError(
        `A file linked by its path cannot be re-pointed from this picker: the path of "${file.name}" cannot be read. Rename its folder back to the recorded path, or ask an agent to point the record at the file's new place.`,
        'file_missing',
      )
    }
    return readPath
  }
  return media.storageType === 'handle' ? readPath : undefined
}

class MediaLibraryService {
  private thumbnailUrlCache = new Map<string, { url: string; marker: string | undefined }>()
  private preparationPromises = new Map<string, Set<Promise<void>>>()

  async waitForMediaPreparation(mediaIds: string[]): Promise<void> {
    const promises = mediaIds.flatMap((mediaId) => [
      ...(this.preparationPromises.get(mediaId) ?? []),
    ])
    if (promises.length === 0) return
    await Promise.allSettled(promises)
  }

  private async parseLottieFile(
    file: File,
  ): Promise<{ width: number; height: number; fps: number; duration: number }> {
    const bytes = new Uint8Array(await file.arrayBuffer())
    const meta = parseLottieFileBytes(bytes)
    if (!meta) {
      throw new Error(`Not a valid Lottie animation: ${file.name}`)
    }

    return {
      width: meta.width,
      height: meta.height,
      fps: meta.frameRate,
      duration: meta.durationSeconds,
    }
  }

  private async generateLottieThumbnailBlob(
    file: File,
    width: number,
    height: number,
  ): Promise<{ blob: Blob; width: number; height: number } | undefined> {
    try {
      const dims = getThumbnailDimensions(Math.max(1, width), Math.max(1, height), 320)
      const url = URL.createObjectURL(file)
      try {
        const { renderLottieThumbnail } =
          await import('@/infrastructure/lottie/lottie-frame-provider')
        const blob = await renderLottieThumbnail(url, dims.width, dims.height)
        return blob ? { blob, width: dims.width, height: dims.height } : undefined
      } finally {
        URL.revokeObjectURL(url)
      }
    } catch (error) {
      logger.warn('Failed to generate Lottie thumbnail:', error)
      return undefined
    }
  }

  private async deleteTranscriptSafely(mediaId: string): Promise<void> {
    try {
      await deleteTranscript(mediaId)
    } catch (error) {
      logger.warn('Failed to delete transcript:', error)
    }
  }

  private async deleteCaptionsSafely(mediaId: string): Promise<void> {
    try {
      await deleteCaptions(mediaId)
    } catch (error) {
      logger.warn('Failed to delete captions:', error)
    }
  }

  private async deleteScenesSafely(mediaId: string): Promise<void> {
    try {
      await deleteScenes(mediaId)
    } catch (error) {
      logger.warn('Failed to delete scenes:', error)
    }
  }

  private async deleteThumbnailsSafely(mediaId: string): Promise<void> {
    this.clearThumbnailCache(mediaId)
    try {
      await deleteThumbnailsByMediaId(mediaId)
    } catch (error) {
      logger.warn('Failed to delete thumbnails:', error)
    }
  }

  private async clearGifFrameCacheSafely(mediaId: string): Promise<void> {
    try {
      const { gifFrameCache } = await importGifFrameCache()
      await gifFrameCache.clearMedia(mediaId)
    } catch (error) {
      logger.warn('Failed to delete GIF frame cache:', error)
    }
  }

  private async clearFilmstripCacheSafely(mediaId: string): Promise<void> {
    try {
      const { filmstripCache } = await importFilmstripCache()
      await filmstripCache.clearMedia(mediaId)
    } catch (error) {
      logger.warn('Failed to delete filmstrip cache:', error)
    }
  }

  private async clearWaveformCacheSafely(mediaId: string): Promise<void> {
    try {
      const { waveformCache } = await importWaveformCache()
      await waveformCache.clearMedia(mediaId)
    } catch (error) {
      logger.warn('Failed to delete waveform cache:', error)
    }
  }

  private async clearReverseConformCacheSafely(mediaId: string): Promise<void> {
    try {
      const { reverseConformService } = await import(
        '@/features/timeline/services/reverse-conform-service'
      )
      await reverseConformService.clearMedia(mediaId)
    } catch (error) {
      logger.warn('Failed to delete reverse-conform cache:', error)
    }
  }

  private async deleteProxySafely(
    media: MediaMetadata,
    options?: { preserveSharedAliases?: boolean },
  ): Promise<void> {
    try {
      const sharedProxyKey = getSharedProxyKey(media)
      if (options?.preserveSharedAliases) {
        const allMedia = await getAllMediaDB()
        const hasSharedAlias = allMedia.some(
          (entry) => entry.id !== media.id && getSharedProxyKey(entry) === sharedProxyKey,
        )

        if (hasSharedAlias) {
          proxyService.clearProxyKey(media.id)
          return
        }
      }

      await proxyService.deleteProxy(media.id, sharedProxyKey)
    } catch (error) {
      logger.warn('Failed to delete proxy:', error)
    } finally {
      proxyService.clearProxyKey(media.id)
    }
  }

  private async deleteOpfsContentIfUnreferenced(media: MediaMetadata): Promise<void> {
    if (media.storageType !== 'opfs') {
      return
    }

    if (!media.contentHash) {
      if (media.opfsPath) {
        try {
          await opfsService.deleteFile(media.opfsPath)
        } catch (error) {
          logger.warn('Failed to delete OPFS file (no contentHash):', error)
        }
      }
      return
    }

    const newRefCount = await decrementContentRef(media.contentHash)

    if (newRefCount !== 0 || !media.opfsPath) {
      return
    }

    try {
      await opfsService.deleteFile(media.opfsPath)
    } catch (error) {
      logger.warn('Failed to delete file from OPFS:', error)
    }

    try {
      await deleteContent(media.contentHash)
    } catch (error) {
      logger.warn('Failed to delete content record:', error)
    }
  }

  private async cleanupMediaIfUnreferenced(media: MediaMetadata): Promise<void> {
    const remainingProjects = await getProjectsUsingMedia(media.id)

    if (remainingProjects.length > 0) {
      return
    }

    await deleteMediaDB(media.id)

    await this.deleteTranscriptSafely(media.id)
    await this.deleteCaptionsSafely(media.id)
    await this.deleteScenesSafely(media.id)
    await this.deleteThumbnailsSafely(media.id)
    await this.clearGifFrameCacheSafely(media.id)
    await this.clearFilmstripCacheSafely(media.id)
    await this.clearWaveformCacheSafely(media.id)
    await this.clearReverseConformCacheSafely(media.id)
    await deletePreviewAudioConform(media, { clearMetadata: false })
    await this.deleteProxySafely(media, { preserveSharedAliases: true })
    await this.deleteOpfsContentIfUnreferenced(media)
  }

  private schedulePostImportWork(
    file: File | null,
    mediaMetadata: MediaMetadata,
    options: {
      isVideo: boolean
      previewAudioCodec?: string
      freshImport?: boolean
      sourceUrl?: string
    },
  ): void {
    if (options.freshImport && options.isVideo) {
      queueImportSideWork({
        media: mediaMetadata,
        ...(file ? { file } : {}),
        ...(options.sourceUrl ? { url: options.sourceUrl } : {}),
      })
    }
    if (!file) return

    if (needsCustomAudioDecoder(options.previewAudioCodec)) {
      enqueueBackgroundMediaWork(() => startPreviewAudioStartupWarm(mediaMetadata.id, file), {
        priority: 'warm',
        delayMs: IMPORT_BACKGROUND_WARM_DELAY_MS,
      })
      enqueueBackgroundMediaWork(() => startPreviewAudioConform(mediaMetadata.id, file), {
        priority: 'heavy',
        delayMs: IMPORT_BACKGROUND_HEAVY_DELAY_MS,
      })
    }

    if (mediaMetadata.mimeType === 'image/gif') {
      enqueueBackgroundMediaWork(
        async () => {
          const blobUrl = URL.createObjectURL(file)
          try {
            const { gifFrameCache } = await importGifFrameCache()
            await gifFrameCache.getGifFrames(mediaMetadata.id, blobUrl)
          } finally {
            URL.revokeObjectURL(blobUrl)
          }
        },
        {
          priority: 'warm',
          delayMs: IMPORT_BACKGROUND_WARM_DELAY_MS,
        },
      )
    }
  }

  private async importMediaFileToOpfs(
    file: File,
    projectId: string,
    options?: { attribution?: MediaAttribution },
  ): Promise<MediaMetadata & { isDuplicate?: boolean; hasUnsupportedCodec?: boolean }> {
    const validationResult = await validateMediaFileContent(file)
    if (!validationResult.valid) {
      throw new Error(validationResult.error)
    }

    const projectMedia = await getMediaForProjectDB(projectId)
    const existingMedia = projectMedia.find(
      (media) => media.fileName === file.name && media.fileSize === file.size,
    )
    if (existingMedia) {
      this.schedulePostImportWork(file, existingMedia, {
        isVideo: existingMedia.mimeType.startsWith('video/'),
        previewAudioCodec: existingMedia.mimeType.startsWith('audio/')
          ? existingMedia.codec
          : existingMedia.audioCodec,
      })
      return { ...existingMedia, isDuplicate: true }
    }

    const resolvedMimeType = getMimeType(file)

    if (isLottieMime(resolvedMimeType)) {
      const lottie = await this.parseLottieFile(file)
      const thumb = await this.generateLottieThumbnailBlob(file, lottie.width, lottie.height)
      const mediaId = crypto.randomUUID()
      const createdAt = Date.now()
      const mediaMetadata: MediaMetadata = {
        id: mediaId,
        storageType: 'workspace',
        fileName: file.name,
        fileSize: file.size,
        mimeType: resolvedMimeType,
        duration: lottie.duration,
        width: lottie.width,
        height: lottie.height,
        fps: lottie.fps,
        codec: 'lottie',
        bitrate: 0,
        tags: [],
        attribution: options?.attribution,
        createdAt,
        updatedAt: createdAt,
      }

      return persistGeneratedMediaAsset({
        file,
        projectId,
        mediaMetadata,
        thumbnailBlob: thumb?.blob,
        thumbnailWidth: thumb?.width,
        thumbnailHeight: thumb?.height,
      })
    }

    const { metadata, thumbnail } = await mediaProcessorService.processMedia(
      file,
      resolvedMimeType,
      { thumbnailTimestamp: 1, fastMetadata: true },
    )

    let thumbnailBlob = thumbnail
    if (!thumbnailBlob && resolvedMimeType === 'image/svg+xml') {
      try {
        thumbnailBlob = await generateThumbnail(file, { maxSize: 320, quality: 0.6 })
      } catch (error) {
        logger.warn('Failed to generate SVG thumbnail on main thread:', error)
      }
    }

    const mediaId = crypto.randomUUID()
    const createdAt = Date.now()
    const codecCheck = mediaProcessorService.hasUnsupportedAudioCodec(metadata)
    const previewAudioCodec =
      metadata.type === 'audio'
        ? metadata.codec
        : metadata.type === 'video'
          ? metadata.audioCodec
          : undefined

    const thumbnailDimensions = thumbnailBlob
      ? metadata.type === 'audio'
        ? { width: 320, height: 180 }
        : getThumbnailDimensions(
            Math.max(1, 'width' in metadata ? metadata.width || 1 : 1),
            Math.max(1, 'height' in metadata ? metadata.height || 1 : 1),
            320,
          )
      : undefined

    const mediaMetadata: MediaMetadata = {
      id: mediaId,
      storageType: 'workspace',
      fileName: file.name,
      fileSize: file.size,
      mimeType: resolvedMimeType,
      droneModel: metadata.type === 'video' ? metadata.droneModel : undefined,
      duration: 'duration' in metadata ? metadata.duration : 0,
      width: 'width' in metadata ? metadata.width : 0,
      height: 'height' in metadata ? metadata.height : 0,
      fps: metadata.type === 'video' ? metadata.fps : 0,
      frameRateMetrics: metadata.type === 'video' ? metadata.frameRateMetrics : undefined,
      codec:
        metadata.type === 'video'
          ? metadata.codec
          : metadata.type === 'audio'
            ? metadata.codec || 'unknown'
            : 'unknown',
      bitrate: 'bitrate' in metadata ? (metadata.bitrate ?? 0) : 0,
      audioCodec: metadata.type === 'video' ? metadata.audioCodec : undefined,
      audioChannels:
        metadata.type === 'video'
          ? metadata.audioChannels
          : metadata.type === 'audio'
            ? metadata.channels
            : undefined,
      audioCodecSupported: metadata.type === 'video' ? metadata.audioCodecSupported : true,
      videoCodecSupported: metadata.type === 'video' ? metadata.videoCodecSupported : true,
      keyframeTimestamps: metadata.type === 'video' ? metadata.keyframeTimestamps : undefined,
      gopInterval: metadata.type === 'video' ? metadata.gopInterval : undefined,
      tags: [],
      createdAt,
      updatedAt: createdAt,
    }

    const persistedMedia = await persistGeneratedMediaAsset({
      file,
      projectId,
      mediaMetadata,
      thumbnailBlob,
      thumbnailWidth: thumbnailDimensions?.width,
      thumbnailHeight: thumbnailDimensions?.height,
    })

    this.schedulePostImportWork(file, persistedMedia, {
      isVideo: metadata.type === 'video',
      previewAudioCodec,
      freshImport: true,
    })

    return {
      ...persistedMedia,
      hasUnsupportedCodec: codecCheck.unsupported,
    }
  }

  async importRecordedAudio(
    file: File,
    projectId: string,
    options: { fallbackDurationMs: number },
  ): Promise<MediaMetadata> {
    if (!projectId) {
      throw new Error('No project selected')
    }

    const rawMimeType = file.type || getMimeType(file)
    const resolvedMimeType = (rawMimeType.split(';')[0]?.trim() || 'audio/webm').replace(
      /^video\/webm$/,
      'audio/webm',
    )

    let probedDuration = 0
    let probedCodec = 'opus'
    let probedBitrate = 0
    let thumbnailBlob: Blob | undefined
    try {
      const { metadata, thumbnail } = await mediaProcessorService.processMedia(
        file,
        resolvedMimeType,
        { fastMetadata: true },
      )
      probedDuration = 'duration' in metadata ? metadata.duration : 0
      if (metadata.type === 'audio' && metadata.codec) {
        probedCodec = metadata.codec
      }
      probedBitrate = 'bitrate' in metadata ? (metadata.bitrate ?? 0) : 0
      thumbnailBlob = thumbnail
    } catch (error) {
      logger.warn('Failed to probe recorded audio; deriving duration by decoding', error)
    }

    let duration = Number.isFinite(probedDuration) && probedDuration > 0 ? probedDuration : 0
    if (duration <= 0) {
      duration = await decodeAudioDurationSeconds(file, options.fallbackDurationMs / 1000)
    }

    const mediaId = crypto.randomUUID()
    const createdAt = Date.now()

    const mediaMetadata: MediaMetadata = {
      id: mediaId,
      storageType: 'workspace',
      fileName: file.name,
      fileSize: file.size,
      mimeType: resolvedMimeType,
      duration,
      width: 0,
      height: 0,
      fps: 0,
      codec: probedCodec,
      bitrate: probedBitrate,
      tags: ['voiceover'],
      createdAt,
      updatedAt: createdAt,
    }

    const persistedMedia = await persistGeneratedMediaAsset({
      file,
      projectId,
      mediaMetadata,
      thumbnailBlob,
      thumbnailWidth: thumbnailBlob ? 320 : undefined,
      thumbnailHeight: thumbnailBlob ? 180 : undefined,
    })

    this.schedulePostImportWork(file, persistedMedia, {
      isVideo: false,
      previewAudioCodec: probedCodec,
    })

    return persistedMedia
  }

  private async fetchMediaFromUrl(url: string): Promise<File> {
    const parsedUrl = parseMediaImportUrl(url.trim())

    let response: Response
    try {
      response = await fetch(parsedUrl.toString())
    } catch (error) {
      logger.warn(`Failed to fetch media URL "${parsedUrl.toString()}":`, error)
      throw new Error(
        'Could not download that URL. The site may block cross-origin downloads, require sign-in, or need a direct file link.',
      )
    }

    if (!response.ok) {
      throw new Error(
        `Failed to download media (${response.status}${response.statusText ? ` ${response.statusText}` : ''}).`,
      )
    }

    const responseMimeType = normalizeMimeType(response.headers.get('content-type'))
    if (isPageMimeType(responseMimeType)) {
      if (isKnownMediaPageHost(parsedUrl.hostname)) {
        throw new Error(
          'YouTube and similar page URLs are not direct media files here yet. Paste a direct MP4/MP3/image URL, or download the media first.',
        )
      }
      throw new Error(
        'That URL points to a web page, not a media file. Paste the direct file URL instead.',
      )
    }

    const blob = await response.blob()
    if (blob.size === 0) {
      throw new Error('The downloaded file was empty.')
    }

    const mimeType = normalizeMimeType(blob.type) || responseMimeType
    const fileName = buildImportedUrlFileName(
      parsedUrl.toString(),
      response.url,
      response.headers.get('content-disposition'),
      mimeType,
    )

    return new File([blob], fileName, {
      type: mimeType || blob.type,
      lastModified: Date.now(),
    })
  }

  async getAllMedia(): Promise<MediaMetadata[]> {
    return getAllMediaDB()
  }

  async getMedia(id: string): Promise<MediaMetadata | null> {
    const media = await getMediaDB(id)
    return media || null
  }

  private buildImportedMediaRecord(
    id: string,
    source: {
      storageType: 'handle' | 'path'
      fileName: string
      fileSize: number
      fileLastModified?: number
      filePath?: string
      fileHandle?: FileSystemFileHandle
    },
    mimeType: string,
    metadata: VideoMetadata | AudioMetadata | ImageMetadata,
    thumbnailId: string | undefined,
  ): MediaMetadata {
    const record: MediaMetadata = {
      id,
      storageType: source.storageType,
      fileName: source.fileName,
      fileSize: source.fileSize,
      fileLastModified: source.fileLastModified,
      filePath: source.filePath,
      fileHandle: source.fileHandle,
      mimeType,
      duration: probeNumber(metadata, 'duration'),
      width: probeNumber(metadata, 'width'),
      height: probeNumber(metadata, 'height'),
      fps: 30,
      codec: 'unknown',
      bitrate: 0,
      audioCodecSupported: true,
      videoCodecSupported: true,
      thumbnailId,
      tags: [],
      createdAt: Date.now(),
      updatedAt: Date.now(),
    }
    if (metadata.type === 'video') {
      applyVideoProbeFields(record, metadata)
      record.bitrate = metadata.bitrate ?? 0
    } else if (metadata.type === 'audio') {
      record.codec = metadata.codec || 'unknown'
      record.bitrate = metadata.bitrate ?? 0
      record.audioChannels = metadata.channels
    }
    return record
  }

  async importMediaWithHandle(
    handle: FileSystemFileHandle,
    projectId: string,
    options?: { storageMode?: 'copy' | 'link' },
  ): Promise<MediaMetadata & { isDuplicate?: boolean; hasUnsupportedCodec?: boolean }> {
    const hasPermission = await ensureFileHandlePermission(handle)
    if (!hasPermission) {
      throw new FileAccessError('Permission denied to access file', 'permission_denied')
    }

    const file = await handle.getFile()

    if (options?.storageMode === 'copy') {
      return this.importMediaFileToOpfs(file, projectId)
    }

    const filePath = getLinkedFilePath(file)

    const validationResult = await validateMediaFileContent(file)
    if (!validationResult.valid) {
      throw new Error(validationResult.error)
    }

    const workspaceMedia = await getAllMediaMetadataDB()
    const workspaceDuplicate = workspaceMedia.find(
      (m) =>
        m.fileName === file.name &&
        m.fileSize === file.size &&
        m.fileLastModified === file.lastModified,
    )
    if (workspaceDuplicate) {
      let resolvedDuplicate = workspaceDuplicate
      if (workspaceDuplicate.storageType === 'handle') {
        resolvedDuplicate = await updateMediaDB(workspaceDuplicate.id, {
          fileHandle: handle,
          fileName: file.name,
          fileSize: file.size,
          fileLastModified: file.lastModified,
          ...(filePath ? { filePath } : {}),
          updatedAt: Date.now(),
        })
      }
      if (resolvedDuplicate.storageType === 'handle') {
        await persistMediaSourceLink(resolvedDuplicate.id, file, filePath)
      } else {
        mirrorSourceToWorkspaceInBackground(resolvedDuplicate.id, file, file.name)
      }
      this.schedulePostImportWork(file, resolvedDuplicate, {
        isVideo: resolvedDuplicate.mimeType.startsWith('video/'),
        previewAudioCodec: resolvedDuplicate.mimeType.startsWith('audio/')
          ? resolvedDuplicate.codec
          : resolvedDuplicate.audioCodec,
      })
      const projectMediaIds = await getProjectMediaIds(projectId).catch(() => [] as string[])
      const alreadyInThisProject = projectMediaIds.includes(resolvedDuplicate.id)
      if (!alreadyInThisProject) {
        await associateMediaWithProject(projectId, resolvedDuplicate.id)
      }
      return { ...resolvedDuplicate, isDuplicate: alreadyInThisProject }
    }

    const projectMediaIds = await getProjectMediaIds(projectId).catch(() => [] as string[])
    const projectMediaIdSet = new Set(projectMediaIds)
    const projectMedia = workspaceMedia.filter((media) => projectMediaIdSet.has(media.id))
    const existingMedia = projectMedia.find(
      (m) =>
        m.fileName === file.name &&
        m.fileSize === file.size &&
        (m.fileLastModified === null || m.fileLastModified === undefined),
    )
    if (existingMedia) {
      const updates: Partial<MediaMetadata> = {
        fileName: file.name,
        fileSize: file.size,
        fileLastModified: file.lastModified,
        updatedAt: Date.now(),
      }

      if (existingMedia.storageType === 'handle' || existingMedia.storageType === 'path' || !existingMedia.opfsPath) {
        if (filePath) {
          updates.storageType = 'path'
          updates.filePath = filePath
          updates.fileHandle = undefined
        } else {
          updates.storageType = 'handle'
          updates.fileHandle = handle
        }
      }

      const refreshedMedia = await updateMediaDB(existingMedia.id, updates)
      if (refreshedMedia.storageType === 'handle') {
        await persistMediaSourceLink(refreshedMedia.id, file, filePath)
      } else {
        mirrorSourceToWorkspaceInBackground(refreshedMedia.id, file, file.name)
      }
      this.schedulePostImportWork(file, refreshedMedia, {
        isVideo: refreshedMedia.mimeType.startsWith('video/'),
        previewAudioCodec: refreshedMedia.mimeType.startsWith('audio/')
          ? refreshedMedia.codec
          : refreshedMedia.audioCodec,
      })
      return { ...refreshedMedia, isDuplicate: true }
    }

    const resolvedMimeType = getMimeType(file)

    if (isLottieMime(resolvedMimeType)) {
      const lottie = await this.parseLottieFile(file)
      const id = crypto.randomUUID()
      const createdAt = Date.now()

      const thumb = await this.generateLottieThumbnailBlob(file, lottie.width, lottie.height)
      let thumbnailId: string | undefined
      if (thumb) {
        try {
          thumbnailId = crypto.randomUUID()
          const thumbnailData: ThumbnailData = {
            id: thumbnailId,
            mediaId: id,
            blob: thumb.blob,
            timestamp: 1,
            width: thumb.width,
            height: thumb.height,
          }
          await saveThumbnailDB(thumbnailData)
        } catch (error) {
          logger.warn('Failed to save Lottie thumbnail:', error)
          thumbnailId = undefined
        }
      }

      const mediaMetadata: MediaMetadata = {
        id,
        storageType: filePath ? 'path' : 'handle',
        ...(filePath ? { filePath } : { fileHandle: handle }),
        fileName: file.name,
        fileSize: file.size,
        fileLastModified: file.lastModified,
        mimeType: resolvedMimeType,
        duration: lottie.duration,
        width: lottie.width,
        height: lottie.height,
        fps: lottie.fps,
        codec: 'lottie',
        bitrate: 0,
        thumbnailId,
        tags: [],
        createdAt,
        updatedAt: createdAt,
      }

      await createMediaDB(mediaMetadata)
      await persistMediaSourceLink(id, file, filePath)
      await associateMediaWithProject(projectId, id)

      return mediaMetadata
    }

    const id = crypto.randomUUID()
    let thumbnailId: string | undefined

    const { metadata, thumbnail } = await mediaProcessorService.processMedia(
      file,
      resolvedMimeType,
      { thumbnailTimestamp: 1, fastMetadata: true },
    )

    let thumbnailBlob = thumbnail
    if (!thumbnailBlob && resolvedMimeType === 'image/svg+xml') {
      try {
        thumbnailBlob = await generateThumbnail(file, { maxSize: 320, quality: 0.6 })
      } catch (error) {
        logger.warn('Failed to generate SVG thumbnail on main thread:', error)
      }
    }
    if (thumbnailBlob) {
      try {
        thumbnailId = crypto.randomUUID()
        const thumbnailData: ThumbnailData = {
          id: thumbnailId,
          mediaId: id,
          blob: thumbnailBlob,
          timestamp: 1,
          width: 320,
          height: 180,
        }
        await saveThumbnailDB(thumbnailData)
      } catch (error) {
        logger.warn('Failed to save thumbnail:', error)
        thumbnailId = undefined
      }
    }

    const codecCheck = mediaProcessorService.hasUnsupportedAudioCodec(metadata)

    const mediaMetadata: MediaMetadata = this.buildImportedMediaRecord(
      id,
      filePath
        ? {
            storageType: 'path',
            filePath,
            fileName: file.name,
            fileSize: file.size,
            fileLastModified: file.lastModified,
          }
        : {
            storageType: 'handle',
            fileHandle: handle,
            fileName: file.name,
            fileSize: file.size,
            fileLastModified: file.lastModified,
          },
      resolvedMimeType,
      metadata,
      thumbnailId,
    )

    await createMediaDB(mediaMetadata)

    await persistMediaSourceLink(id, file, filePath)

    await associateMediaWithProject(projectId, id)

    const previewAudioCodec =
      metadata.type === 'audio'
        ? metadata.codec
        : metadata.type === 'video'
          ? metadata.audioCodec
          : undefined
    this.schedulePostImportWork(file, mediaMetadata, {
      isVideo: metadata.type === 'video',
      previewAudioCodec,
      freshImport: true,
    })

    return {
      ...mediaMetadata,
      hasUnsupportedCodec: codecCheck.unsupported,
    }
  }

  async importMediaBatchWithHandles(
    handles: FileSystemFileHandle[],
    projectId: string,
    onProgress?: (current: number, total: number, fileName: string) => void,
  ): Promise<MediaMetadata[]> {
    const results: MediaMetadata[] = []
    const errors: { file: string; error: string }[] = []

    for (let i = 0; i < handles.length; i++) {
      const handle = handles[i]
      if (!handle) continue

      const file = await handle.getFile().catch(() => null)
      const fileName = file?.name ?? handle.name
      onProgress?.(i + 1, handles.length, fileName)

      try {
        const metadata = await this.importMediaWithHandle(handle, projectId)
        results.push(metadata)
      } catch (error) {
        errors.push({
          file: fileName,
          error: error instanceof Error ? error.message : String(error),
        })
      }
    }

    if (errors.length > 0) {
      logger.warn('Some files failed to import:', errors)
    }

    return results
  }

  async importLinkedPaths(
    sources: readonly LinkedPathSource[],
    projectId: string,
  ): Promise<MediaMetadata[]> {
    if (!projectId) {
      throw new Error('No project selected')
    }
    if (sources.length === 0) return []

    const workspaceMedia = await getAllMediaMetadataDB()
    const planned: PlannedLinkedPath[] = sources.map((source) => ({
      source,
      existing: findExistingMediaForPath(workspaceMedia, source),
    }))
    const probes = await this.probeLinkedPaths(planned)

    const imported: MediaMetadata[] = []
    for (const entry of planned) {
      if (entry.existing) {
        try {
          await associateMediaWithProject(projectId, entry.existing.id)
        } catch (error) {
          logger.warn(`Failed to associate ${entry.existing.id} with ${projectId}:`, error)
        }
        imported.push(entry.existing)
        continue
      }
      const probe = probes.get(entry.source.path)
      if (!probe) throw new Error(`"${entry.source.name}" was not probed`)
      const record = await this.writeLinkedPathRecord(entry.source, probe, projectId)
      this.schedulePostImportWork(null, record, {
        isVideo: record.mimeType.startsWith('video/'),
        freshImport: true,
        sourceUrl: entry.source.url,
      })
      imported.push(record)
    }

    logger.info(`Imported ${imported.length} media by path into ${projectId}`)
    return imported
  }

  private async probeLinkedPath(source: LinkedPathSource): Promise<LinkedPathProbe> {
    const mimeType = getMimeType({ name: source.name, type: '' })
    if (getMediaType(mimeType) === 'unknown') {
      throw new Error(`"${source.name}" is not video, audio or image`)
    }
    try {
      const probed = await mediaProcessorService.processMediaFromUrl(source.url, mimeType, {
        thumbnailTimestamp: 1,
        fastMetadata: true,
        sourcePath: source.path,
      })
      return { mimeType, ...probed }
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error)
      throw new Error(`"${source.name}" could not be read: ${reason}`)
    }
  }

  private async probeLinkedPaths(
    planned: readonly PlannedLinkedPath[],
  ): Promise<Map<string, LinkedPathProbe>> {
    const probes = new Map<string, LinkedPathProbe>()
    const queue = planned.filter((entry) => entry.existing === undefined)
    let failure: Error | null = null
    const probeNext = async (): Promise<void> => {
      while (queue.length > 0 && failure === null) {
        const entry = queue.shift()
        if (!entry) return
        try {
          probes.set(entry.source.path, await this.probeLinkedPath(entry.source))
        } catch (error) {
          failure = error instanceof Error ? error : new Error(String(error))
        }
      }
    }
    const workers = Math.min(LINKED_PATH_PROBE_CONCURRENCY, queue.length)
    await Promise.all(Array.from({ length: workers }, () => probeNext()))
    if (failure !== null) throw failure
    return probes
  }

  private async writeLinkedPathRecord(
    source: LinkedPathSource,
    probe: LinkedPathProbe,
    projectId: string,
  ): Promise<MediaMetadata> {
    const id = crypto.randomUUID()
    let thumbnailId: string | undefined
    if (probe.thumbnail) {
      try {
        thumbnailId = crypto.randomUUID()
        await saveThumbnailDB({
          id: thumbnailId,
          mediaId: id,
          blob: probe.thumbnail,
          timestamp: 1,
          width: 320,
          height: 180,
        })
      } catch (error) {
        logger.warn(`Failed to save the thumbnail of ${source.name}:`, error)
      }
    }

    const record = this.buildImportedMediaRecord(
      id,
      {
        storageType: 'path',
        fileName: source.name,
        fileSize: source.size,
        fileLastModified: source.lastModified,
        filePath: source.path,
      },
      probe.mimeType,
      probe.metadata,
      thumbnailId,
    )
    await createMediaDB(record)
    await writeMediaSourceLink(id, {
      version: 1,
      fileName: source.name,
      fileSize: source.size,
      fileLastModified: source.lastModified,
      filePath: source.path,
    })
    await associateMediaWithProject(projectId, id)
    return record
  }

  async importMediaFromUrl(
    url: string,
    projectId: string,
  ): Promise<MediaMetadata & { isDuplicate?: boolean; hasUnsupportedCodec?: boolean }> {
    if (!projectId) {
      throw new Error('No project selected')
    }

    const file = await this.fetchMediaFromUrl(url)
    return this.importMediaFileToOpfs(file, projectId)
  }

  async importLottieFromUrl(
    url: string,
    projectId: string,
    options?: { fileName?: string; attribution?: MediaAttribution },
  ): Promise<MediaMetadata & { isDuplicate?: boolean }> {
    if (!projectId) {
      throw new Error('No project selected')
    }

    let response: Response
    try {
      response = await fetch(url)
    } catch (error) {
      logger.warn(`Failed to fetch Lottie URL "${url}":`, error)
      throw new Error('Could not download that animation. The source may be offline.')
    }

    if (!response.ok) {
      throw new Error(
        `Failed to download animation (${response.status}${response.statusText ? ` ${response.statusText}` : ''}).`,
      )
    }

    const blob = await response.blob()
    if (blob.size === 0) {
      throw new Error('The downloaded animation was empty.')
    }

    const isJson = url.split(/[?#]/)[0]?.toLowerCase().endsWith('.json') ?? false
    const fileName = `${sanitizeLottieFileName(options?.fileName)}.${isJson ? 'json' : 'lottie'}`
    const file = new File([blob], fileName, { type: 'application/lottie+json' })

    return this.importMediaFileToOpfs(file, projectId, { attribution: options?.attribution })
  }

  async importGeneratedImage(
    file: File,
    projectId: string,
    options?: {
      width?: number
      height?: number
      tags?: string[]
      thumbnailMaxSize?: number
      thumbnailQuality?: number
      codec?: string
    },
  ): Promise<MediaMetadata> {
    if (!projectId) {
      throw new Error('No project selected')
    }

    const resolvedMimeType = file.type || getMimeType(file)
    if (!resolvedMimeType.startsWith('image/')) {
      throw new Error(`Generated file must be an image. Received "${resolvedMimeType}".`)
    }

    const safeWidth =
      Number.isFinite(options?.width) && (options?.width ?? 0) > 0
        ? Math.round(options?.width ?? 0)
        : 0
    const safeHeight =
      Number.isFinite(options?.height) && (options?.height ?? 0) > 0
        ? Math.round(options?.height ?? 0)
        : 0
    const dimensions =
      safeWidth > 0 && safeHeight > 0
        ? { width: safeWidth, height: safeHeight }
        : await getGeneratedImageDimensions(file)

    const mediaId = crypto.randomUUID()
    const createdAt = Date.now()
    const codec = options?.codec ?? resolvedMimeType.split('/')[1] ?? 'unknown'
    const thumbnailMaxSize = options?.thumbnailMaxSize ?? 320
    const thumbnailQuality = options?.thumbnailQuality ?? 0.6

    const mediaMetadata: MediaMetadata = {
      id: mediaId,
      storageType: 'workspace',
      fileName: file.name,
      fileSize: file.size,
      mimeType: resolvedMimeType,
      duration: 0,
      width: dimensions.width,
      height: dimensions.height,
      fps: 0,
      codec,
      bitrate: 0,
      tags: options?.tags ?? [],
      createdAt,
      updatedAt: createdAt,
    }

    let thumbnailBlob: Blob | undefined
    let thumbnailDimensions: { width: number; height: number } | undefined
    try {
      thumbnailBlob = await generateThumbnail(file, {
        maxSize: thumbnailMaxSize,
        quality: thumbnailQuality,
      })
      thumbnailDimensions = getThumbnailDimensions(
        dimensions.width,
        dimensions.height,
        thumbnailMaxSize,
      )
    } catch (error) {
      logger.warn(`Failed to save generated image thumbnail for ${file.name}:`, error)
    }

    return persistGeneratedMediaAsset({
      file,
      projectId,
      mediaMetadata,
      thumbnailBlob,
      thumbnailWidth: thumbnailDimensions?.width,
      thumbnailHeight: thumbnailDimensions?.height,
    })
  }

  async importGeneratedVideo(
    file: File,
    projectId: string,
    options?: { fps?: number; tags?: string[] },
  ): Promise<MediaMetadata> {
    if (!projectId) {
      throw new Error('No project selected')
    }

    const resolvedMimeType = file.type || getMimeType(file)
    if (!resolvedMimeType.startsWith('video/')) {
      throw new Error(`Generated file must be a video. Received "${resolvedMimeType}".`)
    }

    const { metadata, thumbnail } = await mediaProcessorService.processMedia(
      file,
      resolvedMimeType,
      { thumbnailTimestamp: 1, fastMetadata: false },
    )
    if (metadata.type !== 'video') {
      throw new Error(`Generated file did not probe as video (got "${metadata.type}").`)
    }

    const thumbnailDimensions = resolveGeneratedThumbnailSize(thumbnail, metadata)
    const mediaMetadata = buildGeneratedVideoMetadata(file, resolvedMimeType, metadata, options)

    return persistGeneratedMediaAsset({
      file,
      projectId,
      mediaMetadata,
      thumbnailBlob: thumbnail,
      thumbnailWidth: thumbnailDimensions?.width,
      thumbnailHeight: thumbnailDimensions?.height,
    })
  }

  async importGeneratedAudio(
    file: File,
    projectId: string,
    options?: {
      tags?: string[]
      thumbnailMaxSize?: number
      thumbnailQuality?: number
      codec?: string
    },
  ): Promise<MediaMetadata> {
    if (!projectId) {
      throw new Error('No project selected')
    }

    const resolvedMimeType = file.type || getMimeType(file)
    if (!resolvedMimeType.startsWith('audio/')) {
      throw new Error(`Generated file must be audio. Received "${resolvedMimeType}".`)
    }

    const thumbnailMaxSize = options?.thumbnailMaxSize ?? 320
    const thumbnailQuality = options?.thumbnailQuality ?? 0.6
    const { metadata, thumbnail } = await mediaProcessorService.processMedia(
      file,
      resolvedMimeType,
      {
        generateThumbnail: true,
        thumbnailMaxSize,
        thumbnailQuality,
      },
    )

    if (metadata.type !== 'audio') {
      throw new Error(`Expected generated audio metadata, received "${metadata.type}".`)
    }

    const mediaId = crypto.randomUUID()
    const createdAt = Date.now()
    const codec = options?.codec ?? metadata.codec ?? resolvedMimeType.split('/')[1] ?? 'unknown'
    const thumbnailHeight = Math.max(1, Math.round(thumbnailMaxSize * (9 / 16)))
    const mediaMetadata: MediaMetadata = {
      id: mediaId,
      storageType: 'workspace',
      fileName: file.name,
      fileSize: file.size,
      mimeType: resolvedMimeType,
      duration: metadata.duration,
      width: 0,
      height: 0,
      fps: 0,
      codec,
      bitrate: metadata.bitrate ?? 0,
      tags: options?.tags ?? [],
      createdAt,
      updatedAt: createdAt,
    }

    return persistGeneratedMediaAsset({
      file,
      projectId,
      mediaMetadata,
      thumbnailBlob: thumbnail,
      thumbnailWidth: thumbnail ? thumbnailMaxSize : undefined,
      thumbnailHeight: thumbnail ? thumbnailHeight : undefined,
    })
  }

  async deleteMediaFromProject(projectId: string, mediaId: string): Promise<void> {
    const media = await getMediaDB(mediaId)
    if (!media) {
      throw new Error(`Media not found: ${mediaId}`)
    }

    await removeMediaFromProjectDB(projectId, mediaId)

    await this.cleanupMediaIfUnreferenced(media)
  }

  async deleteMediaBatchFromProject(projectId: string, mediaIds: string[]): Promise<void> {
    const uniqueMediaIds = Array.from(new Set(mediaIds.filter(Boolean)))
    if (uniqueMediaIds.length === 0) {
      return
    }

    const mediaById = new Map<string, MediaMetadata>()
    const errors: Array<{ id: string; error: unknown }> = []
    for (const mediaId of uniqueMediaIds) {
      try {
        const media = await getMediaDB(mediaId)
        if (!media) {
          throw new Error(`Media not found: ${mediaId}`)
        }
        mediaById.set(mediaId, media)
      } catch (error) {
        logger.error(`Failed to load media ${mediaId} for project delete:`, error)
        errors.push({ id: mediaId, error })
      }
    }

    if (errors.length === uniqueMediaIds.length) {
      throw new Error(
        `Failed to delete all ${uniqueMediaIds.length} items. Check console for details.`,
      )
    }

    const unlinkIds = uniqueMediaIds.filter((id) => mediaById.has(id))
    await removeMediaBatchFromProjectDB(projectId, unlinkIds)

    for (const mediaId of unlinkIds) {
      try {
        const media = mediaById.get(mediaId)
        if (!media) continue
        await this.cleanupMediaIfUnreferenced(media)
      } catch (error) {
        logger.error(`Failed to delete media ${mediaId}:`, error)
        errors.push({ id: mediaId, error })
      }
    }

    if (errors.length === uniqueMediaIds.length) {
      throw new Error(
        `Failed to delete all ${uniqueMediaIds.length} items. Check console for details.`,
      )
    }

    if (errors.length > 0) {
      logger.warn(
        `Partially deleted: ${uniqueMediaIds.length - errors.length}/${uniqueMediaIds.length} items deleted successfully.`,
      )
    }
  }

  async deleteAllMediaFromProject(projectId: string): Promise<void> {
    const mediaIds = await getProjectMediaIds(projectId)

    for (const mediaId of mediaIds) {
      try {
        await this.deleteMediaFromProject(projectId, mediaId)
      } catch (error) {
        logger.error(`Failed to delete media ${mediaId} from project:`, error)
      }
    }
  }

  async deleteMedia(id: string): Promise<void> {
    const media = await getMediaDB(id)
    if (!media) {
      throw new Error(`Media not found: ${id}`)
    }

    const projectIds = await getProjectsUsingMedia(id)
    for (const projectId of projectIds) {
      try {
        await removeMediaFromProjectDB(projectId, id)
      } catch (error) {
        logger.warn(`Failed to remove project association for ${projectId}:`, error)
      }
    }

    await this.deleteOpfsContentIfUnreferenced(media)

    await this.deleteThumbnailsSafely(id)
    await this.clearGifFrameCacheSafely(id)
    await this.clearFilmstripCacheSafely(id)
    await this.clearWaveformCacheSafely(id)
    await this.clearReverseConformCacheSafely(id)
    await deletePreviewAudioConform(media, { clearMetadata: false })
    await this.deleteProxySafely(media, { preserveSharedAliases: true })

    await deleteMediaDB(id)

    await this.deleteTranscriptSafely(id)
    await this.deleteCaptionsSafely(id)
    await this.deleteScenesSafely(id)
  }

  async deleteMediaBatch(ids: string[]): Promise<void> {
    const errors: Array<{ id: string; error: unknown }> = []

    for (const id of ids) {
      try {
        await this.deleteMedia(id)
      } catch (error) {
        logger.error(`Failed to delete media ${id}:`, error)
        errors.push({ id, error })
      }
    }

    if (errors.length === ids.length) {
      throw new Error(`Failed to delete all ${ids.length} items. Check console for details.`)
    }

    if (errors.length > 0) {
      logger.warn(
        `Partially deleted: ${ids.length - errors.length}/${ids.length} items deleted successfully.`,
      )
    }
  }

  async getMediaForProject(projectId: string): Promise<MediaMetadata[]> {
    return getMediaForProjectDB(projectId)
  }

  async copyMediaToProject(mediaId: string, targetProjectId: string): Promise<void> {
    const media = await getMediaDB(mediaId)
    if (!media) {
      throw new Error(`Media not found: ${mediaId}`)
    }

    await associateMediaWithProject(targetProjectId, mediaId)

    if (media.storageType === 'opfs' && media.contentHash) {
      await incrementContentRef(media.contentHash)
    }
  }

  async getMediaFile(idOrMedia: string | MediaMetadata): Promise<Blob | null> {
    const media = typeof idOrMedia === 'string' ? await getMediaDB(idOrMedia) : idOrMedia

    if (!media) {
      return null
    }
    const id = media.id

    if (media.storageType === 'path') {
      return null
    }

    if (media.storageType === 'workspace') {
      const workspaceSource = await readMediaSourceSafe(id)
      if (workspaceSource) return workspaceSource
      logger.error('Media has no valid storage path:', id)
      return null
    }

    if (media.storageType === 'handle' && media.fileHandle) {
      try {
        const hasPermission = await ensureFileHandlePermission(media.fileHandle)
        if (!hasPermission) {
          throw new FileAccessError(
            `Permission denied for "${media.fileName}". Please re-grant access.`,
            'permission_denied',
          )
        }

        return await media.fileHandle.getFile()
      } catch (error) {
        if (error instanceof FileAccessError) {
          throw error
        }
        logger.warn('Failed to get file from handle:', error)
        throw new FileAccessError(
          `File "${media.fileName}" not found. It may have been moved or deleted.`,
          'file_missing',
        )
      }
    }

    if (media.opfsPath) {
      try {
        const blob = await opfsService.getFileBlob(media.opfsPath)
        const normalized =
          blob.type === media.mimeType || !media.mimeType
            ? blob
            : new Blob([blob], { type: media.mimeType })
        mirrorSourceToWorkspaceInBackground(id, normalized, media.fileName)
        return normalized
      } catch (error) {
        logger.warn(
          'Failed to get OPFS media as file blob, falling back to ArrayBuffer read:',
          error,
        )
        try {
          const arrayBuffer = await opfsService.getFile(media.opfsPath)
          const blob = new Blob([arrayBuffer], { type: media.mimeType })
          mirrorSourceToWorkspaceInBackground(id, blob, media.fileName)
          return blob
        } catch (fallbackError) {
          logger.warn('OPFS read failed; trying workspace fallback:', fallbackError)
          const fallback = await readMediaSourceSafe(id)
          if (fallback) return fallback
          logger.error('Failed to get media file from OPFS:', fallbackError)
          return null
        }
      }
    }

    const workspaceSource = await readMediaSourceSafe(id)
    if (workspaceSource) return workspaceSource

    logger.error('Media has no valid storage path:', id)
    return null
  }

  async mirrorOpfsMediaToWorkspace(media: MediaMetadata[]): Promise<{ mirrored: number }> {
    const candidates = media.filter((m) => m.storageType === 'opfs' && !!m.opfsPath)
    if (candidates.length === 0) return { mirrored: 0 }

    let mirrored = 0
    await mapWithConcurrency(candidates, 4, async (m) => {
      try {
        if (await hasMediaSource(m.id)) return
        const blob = await opfsService.getFileBlob(m.opfsPath!)
        await writeMediaSource(m.id, blob, m.fileName, { strict: true })
        mirrored++
      } catch (error) {
        logger.warn(`mirrorOpfsMediaToWorkspace(${m.id}) skipped:`, error)
      }
    })

    if (mirrored > 0) {
      logger.info(`Mirrored ${mirrored} OPFS media source(s) into the workspace folder`)
    }
    return { mirrored }
  }

  async needsPermission(id: string): Promise<boolean> {
    const media = await getMediaDB(id)
    if (!media || media.storageType !== 'handle' || !media.fileHandle) {
      return false
    }

    try {
      const permission = await media.fileHandle.queryPermission({ mode: 'read' })
      return permission !== 'granted'
    } catch {
      return true
    }
  }

  async requestPermission(id: string): Promise<boolean> {
    const media = await getMediaDB(id)
    if (!media || media.storageType !== 'handle' || !media.fileHandle) {
      return true
    }

    return ensureFileHandlePermission(media.fileHandle)
  }

  async getMediaNeedingPermission(): Promise<MediaMetadata[]> {
    const allMedia = await getAllMediaDB()
    const needsPermission: MediaMetadata[] = []

    for (const media of allMedia) {
      if (media.storageType === 'handle' && media.fileHandle) {
        try {
          const permission = await media.fileHandle.queryPermission({ mode: 'read' })
          if (permission !== 'granted') {
            needsPermission.push(media)
          }
        } catch {
          needsPermission.push(media)
        }
      }
    }

    return needsPermission
  }

  private async probeRelinkMetadata(
    filePath: string | undefined,
    file: File | undefined,
    fallbackMimeType: string,
  ): Promise<Partial<MediaMetadata>> {
    const probedUpdates: Partial<MediaMetadata> & { sampleRate?: number } = {}
    const nativeProbe = typeof window !== 'undefined' ? window.editorHost?.media?.probe : undefined
    if (filePath && nativeProbe) {
      try {
        const probed = await nativeProbe(filePath)
        if (typeof probed.duration === 'number' && Number.isFinite(probed.duration) && probed.duration > 0) {
          probedUpdates.duration = probed.duration
        }
        if (typeof probed.width === 'number' && probed.width > 0) probedUpdates.width = probed.width
        if (typeof probed.height === 'number' && probed.height > 0) probedUpdates.height = probed.height
        if (typeof probed.fps === 'number' && Number.isFinite(probed.fps) && probed.fps > 0) {
          probedUpdates.fps = probed.fps
        }
        if (probed.codec) probedUpdates.codec = probed.codec
        if (probed.audioCodec) probedUpdates.audioCodec = probed.audioCodec
        if (typeof probed.audioChannels === 'number' && probed.audioChannels > 0) {
          probedUpdates.audioChannels = probed.audioChannels
        }
        if (typeof probed.audioSampleRate === 'number' && probed.audioSampleRate > 0) {
          probedUpdates.sampleRate = probed.audioSampleRate
        }
        return probedUpdates
      } catch {
        // Fall through to file-based probing when available.
      }
    }
    if (file) {
      try {
        const mimeType = getMimeType(file) || fallbackMimeType
        const { metadata } = await mediaProcessorService.processMedia(file, mimeType, {
          generateThumbnail: false,
          fastMetadata: true,
          ...(filePath ? { sourcePath: filePath } : {}),
        })
        if (metadata.type === 'video') {
          if (metadata.duration > 0) probedUpdates.duration = metadata.duration
          if (metadata.width > 0) probedUpdates.width = metadata.width
          if (metadata.height > 0) probedUpdates.height = metadata.height
          if (metadata.fps > 0) probedUpdates.fps = metadata.fps
          if (metadata.codec) probedUpdates.codec = metadata.codec
          if (metadata.audioCodec) probedUpdates.audioCodec = metadata.audioCodec
          if (metadata.audioChannels) probedUpdates.audioChannels = metadata.audioChannels
        } else if (metadata.type === 'audio') {
          if (metadata.duration > 0) probedUpdates.duration = metadata.duration
          if (metadata.codec) probedUpdates.audioCodec = metadata.codec
          if (metadata.channels) probedUpdates.audioChannels = metadata.channels
          if (metadata.sampleRate) probedUpdates.sampleRate = metadata.sampleRate
        } else if (metadata.type === 'image') {
          if (metadata.width > 0) probedUpdates.width = metadata.width
          if (metadata.height > 0) probedUpdates.height = metadata.height
        }
      } catch {
        // Best-effort probe; keep existing metadata if unreadable in headless/mock contexts.
      }
    }
    return probedUpdates
  }

  async relinkMediaHandle(
    mediaId: string,
    newHandle: FileSystemFileHandle,
  ): Promise<MediaMetadata> {
    const media = await getMediaDB(mediaId)
    if (!media) {
      throw new Error(`Media not found: ${mediaId}`)
    }

    const hasPermission = await ensureFileHandlePermission(newHandle)
    if (!hasPermission) {
      throw new FileAccessError('Permission denied for the selected file', 'permission_denied')
    }

    const file = await newHandle.getFile()
    const filePath = relinkedPath(media, file, getLinkedFilePath(file))
    const linked = media.storageType === 'handle'
    const probedMetadata = await this.probeRelinkMetadata(filePath, file, media.mimeType)

    const updated = await updateMediaDB(mediaId, {
      ...probedMetadata,
      ...(filePath ? { storageType: 'path' as const, filePath, fileHandle: undefined } : { fileHandle: newHandle }),
      fileName: file.name,
      fileSize: file.size,
      fileLastModified: file.lastModified,
      updatedAt: Date.now(),
    })

    if (filePath || linked) {
      await persistMediaSourceLink(mediaId, file, filePath)
    }

    return updated
  }

  async relinkMediaPath(
    mediaId: string,
    info: { path: string; name: string; size: number; mtimeMs: number },
  ): Promise<MediaMetadata> {
    const media = await getMediaDB(mediaId)
    if (!media) {
      throw new Error(`Media not found: ${mediaId}`)
    }
    const probedMetadata = await this.probeRelinkMetadata(info.path, undefined, media.mimeType)
    const updated = await updateMediaDB(mediaId, {
      ...probedMetadata,
      storageType: 'path',
      filePath: info.path,
      fileHandle: undefined,
      fileName: info.name,
      fileSize: info.size,
      fileLastModified: Math.round(info.mtimeMs),
      updatedAt: Date.now(),
    })
    await writeMediaSourceLink(mediaId, {
      version: 1,
      fileName: info.name,
      fileSize: info.size,
      fileLastModified: Math.round(info.mtimeMs),
      filePath: info.path,
    })
    return updated
  }

  async updateMediaCaptions(
    mediaId: string,
    captions: NonNullable<MediaMetadata['aiCaptions']>,
    options?: {
      service?: string
      model?: string
      sampleIntervalSec?: number
      embeddingModel?: string
      embeddingDim?: number
      imageEmbeddingModel?: string
      imageEmbeddingDim?: number
      contentHash?: string
    },
  ): Promise<MediaMetadata> {
    const existingEnvelope = await readAiOutput(mediaId, 'captions').catch(() => undefined)
    const existingSampleInterval = (() => {
      const fromData = existingEnvelope?.data.sampleIntervalSec
      if (typeof fromData === 'number') return fromData
      const fromParams = (existingEnvelope?.params as { sampleIntervalSec?: unknown } | undefined)
        ?.sampleIntervalSec
      return typeof fromParams === 'number' ? fromParams : undefined
    })()

    const resolvedOptions = {
      service: options?.service ?? existingEnvelope?.service ?? 'lfm-captioning',
      model: options?.model ?? existingEnvelope?.model ?? 'lfm-2.5-vl',
      sampleIntervalSec: options?.sampleIntervalSec ?? existingSampleInterval,
      embeddingModel: options?.embeddingModel ?? existingEnvelope?.data.embeddingModel,
      embeddingDim: options?.embeddingDim ?? existingEnvelope?.data.embeddingDim,
      imageEmbeddingModel:
        options?.imageEmbeddingModel ?? existingEnvelope?.data.imageEmbeddingModel,
      imageEmbeddingDim: options?.imageEmbeddingDim ?? existingEnvelope?.data.imageEmbeddingDim,
      contentHash: options?.contentHash ?? existingEnvelope?.data.contentHash,
    }

    try {
      await saveCaptions({
        mediaId,
        captions,
        service: resolvedOptions.service,
        model: resolvedOptions.model,
        sampleIntervalSec: resolvedOptions.sampleIntervalSec,
        embeddingModel: resolvedOptions.embeddingModel,
        embeddingDim: resolvedOptions.embeddingDim,
        imageEmbeddingModel: resolvedOptions.imageEmbeddingModel,
        imageEmbeddingDim: resolvedOptions.imageEmbeddingDim,
        contentHash: resolvedOptions.contentHash,
      })
    } catch (error) {
      logger.warn(
        `Failed to persist captions for ${mediaId}; metadata mirror will still update`,
        error,
      )
    }
    return updateMediaDB(mediaId, { aiCaptions: captions })
  }

  async getMediaBlobUrl(id: string): Promise<string | null> {
    const file = await this.getMediaFile(id)

    if (!file) {
      return null
    }

    return URL.createObjectURL(file)
  }

  async getThumbnail(mediaId: string): Promise<ThumbnailData | null> {
    const thumbnail = await getThumbnailByMediaId(mediaId)
    return thumbnail || null
  }

  async getThumbnailBlobUrl(mediaId: string, thumbnailId?: string): Promise<string | null> {
    const cached = this.thumbnailUrlCache.get(mediaId)
    if (cached && (thumbnailId === undefined || cached.marker === thumbnailId)) {
      return cached.url
    }

    const thumbnail = await this.getThumbnail(mediaId)

    if (!thumbnail) {
      return null
    }

    const raced = this.thumbnailUrlCache.get(mediaId)
    if (raced && (thumbnailId === undefined || raced.marker === thumbnailId)) {
      return raced.url
    }

    return this.cacheThumbnailUrl(mediaId, thumbnail.blob, thumbnailId)
  }

  private cacheThumbnailUrl(mediaId: string, blob: Blob, marker: string | undefined): string {
    const existing = this.thumbnailUrlCache.get(mediaId)
    if (existing) {
      URL.revokeObjectURL(existing.url)
    }
    const url = URL.createObjectURL(blob)
    this.thumbnailUrlCache.set(mediaId, { url, marker })
    return url
  }

  async prefetchThumbnails(items: Array<{ id: string; thumbnailId?: string }>): Promise<void> {
    const markerById = new Map(items.map((item) => [item.id, item.thumbnailId]))
    const uncached = items
      .filter((item) => {
        const cached = this.thumbnailUrlCache.get(item.id)
        return !cached || cached.marker !== item.thumbnailId
      })
      .map((item) => item.id)
    if (uncached.length === 0) return

    const blobs = await getThumbnailsByMediaIds(uncached)
    for (const [mediaId, blob] of blobs) {
      const marker = markerById.get(mediaId)
      const cached = this.thumbnailUrlCache.get(mediaId)
      if (cached && cached.marker === marker) continue
      this.cacheThumbnailUrl(mediaId, blob, marker)
    }
  }

  clearThumbnailCache(mediaId: string): void {
    const cached = this.thumbnailUrlCache.get(mediaId)
    if (cached) {
      URL.revokeObjectURL(cached.url)
      this.thumbnailUrlCache.delete(mediaId)
    }
  }

  async validateSync(): Promise<{
    orphanedMetadata: string[]
    orphanedFiles: string[]
  }> {
    const allMedia = await getAllMediaDB()
    const orphanedMetadata: string[] = []
    const orphanedFiles: string[] = []

    for (const media of allMedia) {
      if (media.storageType === 'opfs' && media.opfsPath) {
        try {
          await opfsService.getFile(media.opfsPath)
        } catch {
          orphanedMetadata.push(media.id)
        }
      }
    }

    return { orphanedMetadata, orphanedFiles }
  }

  async repairSync(): Promise<{ cleaned: number }> {
    const { orphanedMetadata } = await this.validateSync()

    for (const id of orphanedMetadata) {
      try {
        const media = await getMediaDB(id)
        await this.deleteThumbnailsSafely(id)
        if (media) {
          await deletePreviewAudioConform(media, { clearMetadata: false })
        }
        await deleteMediaDB(id)
      } catch (error) {
        logger.error(`Failed to cleanup orphaned metadata ${id}:`, error)
      }
    }

    return { cleaned: orphanedMetadata.length }
  }
}

export const mediaLibraryService = new MediaLibraryService()
