import type { VideoFrameRateMetrics } from '@/types/storage'

export interface VideoMetadata {
  type: 'video'
  duration: number
  width: number
  height: number
  fps: number
  frameRateMetrics?: VideoFrameRateMetrics
  codec: string
  bitrate: number
  audioCodec?: string
  /** Channels of the embedded audio stream, when it has one. */
  audioChannels?: number
  audioCodecSupported: boolean
  videoCodecSupported: boolean
  keyframeTimestamps?: number[]
  gopInterval?: number
  droneModel?: string
}

export interface AudioMetadata {
  type: 'audio'
  duration: number
  codec?: string
  channels?: number
  sampleRate?: number
  bitrate?: number
}

export interface ImageMetadata {
  type: 'image'
  width: number
  height: number
  warnings?: string[]
}

export interface GltfMetadata {
  type: 'gltf'
  codec: string
}

interface ProcessMediaRequest {
  type: 'process'
  requestId: string
  file?: File
  sourceUrl?: string
  mimeType: string
  options?: {
    thumbnailMaxSize?: number
    thumbnailQuality?: number
    thumbnailTimestamp?: number
    generateThumbnail?: boolean
    fastMetadata?: boolean
    sourcePath?: string
    mediaId?: string
  }
}

type MediaMetadataResult = VideoMetadata | AudioMetadata | ImageMetadata | GltfMetadata

type ProcessMediaOptions = NonNullable<ProcessMediaRequest['options']>

interface ProcessMediaResult {
  metadata: MediaMetadataResult
  thumbnail?: Blob
}

async function probeNative(
  absPath: string,
  options?: ProcessMediaOptions,
): Promise<ProcessMediaResult> {
  const mediaBridge = window.editorHost?.media
  if (!mediaBridge) {
    throw new Error('Native media bridge is unavailable')
  }
  const probed = await mediaBridge.probe(absPath)

  let metadata: MediaMetadataResult
  if (probed.mediaType === 'video') {
    metadata = {
      type: 'video',
      duration: probed.duration,
      width: probed.width,
      height: probed.height,
      fps: probed.fps || 30,
      frameRateMetrics: {
        underlyingFrameRate: probed.fps || null,
        bestGuessFrameRate: probed.fps || 30,
        minFrameRate: probed.minFps || probed.fps || 30,
        maxFrameRate: probed.maxFps || probed.fps || 30,
        averageFrameRate: probed.fps || 30,
        medianFrameRate: probed.fps || 30,
        frameRateIsConstant: probed.frameRateIsConstant,
        probedPacketCount: probed.keyframeTimestamps.length,
      },
      codec: probed.codec ?? 'unknown',
      bitrate: probed.bitrate,
      audioCodec: probed.audioCodec ?? undefined,
      audioChannels: probed.audioChannels ?? undefined,
      audioCodecSupported: probed.audioCodecSupported,
      videoCodecSupported: true,
      keyframeTimestamps: [...probed.keyframeTimestamps],
      gopInterval: probed.gopInterval > 0 ? probed.gopInterval : undefined,
      droneModel: probed.droneModel ?? undefined,
    }
  } else if (probed.mediaType === 'audio') {
    metadata = {
      type: 'audio',
      duration: probed.duration,
      codec: probed.audioCodec ?? undefined,
      channels: probed.audioChannels ?? undefined,
      sampleRate: probed.audioSampleRate ?? undefined,
      bitrate: probed.bitrate,
    }
  } else if (probed.mediaType === 'gltf') {
    metadata = { type: 'gltf', codec: probed.codec ?? 'gltf' }
  } else {
    metadata = {
      type: 'image',
      width: probed.width,
      height: probed.height,
      ...(probed.warnings && probed.warnings.length > 0 ? { warnings: [...probed.warnings] } : {}),
    }
  }

  let thumbnail: Blob | undefined
  if (
    options?.generateThumbnail !== false &&
    (probed.mediaType === 'video' || probed.mediaType === 'image')
  ) {
    const maxW = options?.thumbnailMaxSize ?? 320
    const aspect = probed.height > 0 && probed.width > 0 ? probed.height / probed.width : 9 / 16
    const maxH =
      probed.mediaType === 'image' ? maxW : Math.max(2, Math.round(maxW * aspect))
    const ts =
      probed.mediaType === 'image'
        ? 0
        : Math.min(options?.thumbnailTimestamp ?? 1, Math.max(0, probed.duration * 0.5))
    try {
      const cacheMediaId = options?.mediaId ?? crypto.randomUUID()
      const thumbUrl = await mediaBridge.extractThumbnail(cacheMediaId, absPath, ts, maxW, maxH)
      const res = await fetch(thumbUrl)
      if (res.ok) thumbnail = await res.blob()
    } catch {
      // Best-effort thumbnail generation; metadata stays valid.
    }
  }

  return { metadata, thumbnail }
}

class MediaProcessorService {
  async processMedia(
    file: File,
    mimeType: string,
    options?: ProcessMediaOptions,
  ): Promise<ProcessMediaResult> {
    const host = typeof window !== 'undefined' ? window.editorHost : undefined
    const absPath = options?.sourcePath ?? host?.files?.getPathForFile(file)
    if (host?.media && absPath) {
      return probeNative(absPath, options)
    }
    if (mimeType.startsWith('image/') && typeof createImageBitmap === 'function') {
      const bmp = await createImageBitmap(file)
      const dimensions = { width: bmp.width, height: bmp.height }
      bmp.close()
      return {
        metadata: {
          type: 'image',
          width: dimensions.width,
          height: dimensions.height,
        },
      }
    }
    throw new Error(`Native host media bridge is required to probe ${file.name}`)
  }

  async processMediaFromUrl(
    sourceUrl: string,
    _mimeType: string,
    options?: ProcessMediaOptions,
  ): Promise<ProcessMediaResult> {
    const host = typeof window !== 'undefined' ? window.editorHost : undefined
    if (host?.media && options?.sourcePath) {
      return probeNative(options.sourcePath, options)
    }
    throw new Error(`Native host media path is required to probe ${sourceUrl}`)
  }

  async processMediaBatch(
    files: Array<{ file: File; mimeType: string }>,
    concurrency = 3,
    onProgress?: (completed: number, total: number) => void,
  ): Promise<Array<ProcessMediaResult | Error>> {
    const results: Array<ProcessMediaResult | Error> = new Array(files.length)
    let completed = 0
    const chunks: Array<Array<{ index: number; file: File; mimeType: string }>> = []
    for (let i = 0; i < files.length; i += concurrency) {
      chunks.push(
        files.slice(i, i + concurrency).map((f, j) => ({
          index: i + j,
          ...f,
        })),
      )
    }
    for (const chunk of chunks) {
      const chunkResults = await Promise.allSettled(
        chunk.map(({ file, mimeType }) => this.processMedia(file, mimeType)),
      )
      for (let i = 0; i < chunkResults.length; i++) {
        const result = chunkResults[i]
        const chunkItem = chunk[i]
        if (!result || !chunkItem) continue
        const originalIndex = chunkItem.index
        if (result.status === 'fulfilled') {
          results[originalIndex] = result.value
        } else {
          const reason = result.reason as Error | undefined
          results[originalIndex] = new Error(reason?.message || 'Processing failed')
        }
        completed++
        onProgress?.(completed, files.length)
      }
    }
    return results
  }

  hasUnsupportedAudioCodec(metadata: MediaMetadataResult): {
    unsupported: boolean
    codec?: string
  } {
    if (metadata.type === 'video') {
      return {
        unsupported: !metadata.audioCodecSupported,
        codec: metadata.audioCodec,
      }
    }
    return { unsupported: false }
  }

  dispose(): void {}
}

export async function extractNativeImageThumbnailBlob(
  mediaId: string,
  absPath: string,
  _width: number,
  _height: number,
  maxSize = 320,
): Promise<Blob | null> {
  const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
  if (!mediaBridge?.extractThumbnail) return null
  try {
    const thumbUrl = await mediaBridge.extractThumbnail(mediaId, absPath, 0, maxSize, maxSize)
    const res = await fetch(thumbUrl)
    return res.ok ? await res.blob() : null
  } catch {
    return null
  }
}

export const mediaProcessorService = new MediaProcessorService()
