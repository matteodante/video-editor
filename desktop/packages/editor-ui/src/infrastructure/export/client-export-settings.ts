import type { ExportSettings, ExtendedExportSettings, SubtitleExportMode } from '@/types/export'
import type { ExportOutputDestination } from '@/studio/export-file/destination'
import { resolveVideoBitrate } from './video-bitrate'

type ClientVideoCodec = 'avc' | 'hevc' | 'vp8' | 'vp9' | 'av1'
export type ClientAudioCodec = 'aac' | 'opus' | 'mp3' | 'pcm-s16'
export type ClientCodec = ClientVideoCodec

export type ClientVideoContainer = 'mp4' | 'webm' | 'mov' | 'mkv'
export type ClientAudioContainer = 'mp3' | 'aac' | 'wav'
export type ClientContainer = ClientVideoContainer | ClientAudioContainer
type ExportVideoCodec = Exclude<ExportSettings['codec'], 'prores'>

export type ExportMode = 'video' | 'audio'

export interface ClientExportSettings {
  mode: ExportMode
  codec: ClientCodec
  audioCodec?: ClientAudioCodec
  container: ClientContainer
  quality: 'low' | 'medium' | 'high' | 'ultra'
  resolution: { width: number; height: number }
  fps: number
  audioBitrate?: number
  videoBitrate?: number
  bitrateMode?: 'constant' | 'variable'
  smartCopy?: boolean
  sampleRate?: number
  subtitleMode?: SubtitleExportMode
  destination?: ExportOutputDestination
}

export interface RenderProgress {
  phase: 'preparing' | 'rendering' | 'encoding' | 'finalizing'
  progress: number
  currentFrame?: number
  totalFrames?: number
  message?: string
}

export interface ClientRenderResult {
  blob: Blob
  mimeType: string
  duration: number
  fileSize: number
  directOutput?: true
  subtitleSidecar?: { filename: string; content: string }
}

export interface CodecSupportCheckOptions {
  width: number
  height: number
  bitrate?: number
}

const EXPORT_CODEC_TO_CLIENT_CODEC: Record<ExportSettings['codec'], ClientCodec> = {
  h264: 'avc',
  h265: 'hevc',
  vp8: 'vp8',
  vp9: 'vp9',
  av1: 'av1',
  prores: 'avc',
}

const CLIENT_CODEC_TO_CONTAINER: Record<ClientCodec, ClientVideoContainer> = {
  avc: 'mp4',
  hevc: 'mp4',
  vp8: 'webm',
  vp9: 'webm',
  av1: 'webm',
}

const EXPORT_VIDEO_CODECS_BY_CONTAINER: Record<ClientVideoContainer, ExportVideoCodec[]> = {
  mp4: ['h264', 'h265'],
  mov: ['h264', 'h265'],
  webm: ['vp9', 'vp8', 'av1'],
  mkv: ['h264', 'h265', 'vp9', 'vp8', 'av1'],
}

const CLIENT_VIDEO_CODECS_BY_CONTAINER: Record<ClientVideoContainer, ClientCodec[]> = {
  mp4: ['avc', 'hevc'],
  mov: ['avc', 'hevc'],
  webm: ['vp9', 'vp8', 'av1'],
  mkv: ['avc', 'hevc', 'vp9', 'vp8', 'av1'],
}

const DEFAULT_VIDEO_CODEC_BY_CONTAINER: Record<ClientVideoContainer, ExportVideoCodec> = {
  mp4: 'h264',
  mov: 'h264',
  webm: 'vp9',
  mkv: 'h264',
}

const DEFAULT_FALLBACK_CODEC_ORDER: ClientCodec[] = ['avc', 'hevc', 'vp9', 'vp8', 'av1']

export function mapNativeCapabilitiesToClientCodecs(codecs: readonly string[]): ClientCodec[] {
  const supported = new Set<ClientCodec>()
  for (const raw of codecs) {
    const codec = raw.trim().toLowerCase()
    if (codec === 'h264' || codec === 'avc') supported.add('avc')
    else if (codec === 'hevc' || codec === 'hevc_main10' || codec === 'h265') supported.add('hevc')
    else if (codec === 'vp9' || codec === 'webm_vp9_alpha') supported.add('vp9')
    else if (codec === 'vp8') supported.add('vp8')
    else if (codec === 'av1') supported.add('av1')
  }
  return DEFAULT_FALLBACK_CODEC_ORDER.filter((codec) => supported.has(codec))
}

export function isNativeAudioCodecSupported(
  audioCodec: ClientAudioCodec,
  audioCodecs: readonly string[],
): boolean {
  const normalized = new Set(audioCodecs.map((codec) => codec.trim().toLowerCase()))
  switch (audioCodec) {
    case 'aac':
      return normalized.has('aac')
    case 'opus':
      return normalized.has('opus')
    case 'mp3':
      return normalized.has('mp3')
    case 'pcm-s16':
      return normalized.has('pcm_s16le') || normalized.has('pcm_s24le')
  }
}

export function getCompatibleVideoCodecs(container: ClientVideoContainer): ExportVideoCodec[] {
  return [...EXPORT_VIDEO_CODECS_BY_CONTAINER[container]]
}

export function getDefaultVideoCodec(container: ClientVideoContainer): ExportVideoCodec {
  return DEFAULT_VIDEO_CODEC_BY_CONTAINER[container]
}

export function mapExportCodecToClientCodec(codec: ExportSettings['codec']): ClientCodec {
  return EXPORT_CODEC_TO_CLIENT_CODEC[codec]
}

export function getPreferredContainerForCodec(codec: ClientCodec): ClientVideoContainer {
  return CLIENT_CODEC_TO_CONTAINER[codec]
}

function isVideoCodecCompatibleWithContainer(
  codec: ClientCodec,
  container: ClientVideoContainer,
): boolean {
  return CLIENT_VIDEO_CODECS_BY_CONTAINER[container].includes(codec)
}

export function selectFallbackVideoCodec(
  supportedCodecs: ClientCodec[],
  container?: ClientVideoContainer,
): ClientCodec | null {
  const candidates = container
    ? CLIENT_VIDEO_CODECS_BY_CONTAINER[container]
    : DEFAULT_FALLBACK_CODEC_ORDER

  return candidates.find((codec) => supportedCodecs.includes(codec)) ?? null
}

export function parseAudioBitrate(value: string | undefined): number | undefined {
  const match = /^(\d+)k$/i.exec(value?.trim() ?? '')
  if (!match) return undefined
  const bitrate = Number.parseInt(match[1]!, 10) * 1000
  return bitrate >= 32_000 && bitrate <= 512_000 ? bitrate : undefined
}

export function mapToClientSettings(
  settings: ExportSettings | ExtendedExportSettings,
  fps: number,
): ClientExportSettings {
  const codec = mapExportCodecToClientCodec(settings.codec)
  const container = getPreferredContainerForCodec(codec)
  const subtitleMode =
    'subtitleMode' in settings ? (settings as ExtendedExportSettings).subtitleMode : undefined

  return {
    mode: 'video',
    codec,
    container,
    quality: settings.quality,
    resolution: settings.resolution,
    fps,
    videoBitrate: resolveVideoBitrate({
      codec: settings.codec,
      quality: settings.quality,
      width: settings.resolution.width,
      height: settings.resolution.height,
      fps,
      rateControl: settings.rateControl,
      customBitrate: settings.videoBitrate,
      sourceVideo: settings.sourceVideo,
    }),
    bitrateMode: settings.rateControl === 'constant' ? 'constant' : 'variable',
    smartCopy: settings.smartCopy ?? true,
    audioBitrate: parseAudioBitrate(settings.audioBitrate) ?? 192_000,
    subtitleMode,
  }
}

export function getDefaultAudioCodec(container: ClientContainer): ClientAudioCodec {
  switch (container) {
    case 'mp4':
    case 'mov':
      return 'aac'
    case 'webm':
    case 'mkv':
      return 'opus'
    case 'mp3':
      return 'mp3'
    case 'wav':
      return 'pcm-s16'
    default:
      return 'aac'
  }
}

function isAudioOnlyContainer(container: ClientContainer): container is ClientAudioContainer {
  return ['mp3', 'wav', 'aac'].includes(container)
}

export async function getSupportedCodecs(
  _widthOrOptions?: number | CodecSupportCheckOptions,
  _height?: number,
): Promise<ClientCodec[]> {
  const exportBridge = typeof window !== 'undefined' ? window.editorHost?.export : undefined
  if (!exportBridge) return []
  const caps = await exportBridge.capabilities()
  return mapNativeCapabilitiesToClientCodecs(caps.codecs)
}

export type OutputFastStart = false | 'in-memory' | 'reserve'

export async function createOutputFormat(
  container: ClientContainer,
  options?: {
    fastStart?: OutputFastStart
  },
) {
  const mediabunny = await import('mediabunny')
  const {
    Mp4OutputFormat,
    WebMOutputFormat,
    MovOutputFormat,
    MkvOutputFormat,
    Mp3OutputFormat,
    WavOutputFormat,
    AdtsOutputFormat,
  } = mediabunny
  const fastStart = options?.fastStart ?? false

  switch (container) {
    case 'mp4':
      return new Mp4OutputFormat({ fastStart })
    case 'mov':
      return new MovOutputFormat({ fastStart })
    case 'webm':
      return new WebMOutputFormat()
    case 'mkv':
      return new MkvOutputFormat()
    case 'mp3':
      return new Mp3OutputFormat()
    case 'aac':
      return new AdtsOutputFormat()
    case 'wav':
      return new WavOutputFormat()
    default:
      return new Mp4OutputFormat({ fastStart })
  }
}

export function getMimeType(container: ClientContainer, codec?: ClientCodec): string {
  if (container === 'mp3') return 'audio/mpeg'
  if (container === 'aac') return 'audio/aac'
  if (container === 'wav') return 'audio/wav'

  if (container === 'mp4' || container === 'mov') {
    if (codec === 'avc') return `video/${container}; codecs="avc1.42E01E"`
    if (codec === 'hevc') return `video/${container}; codecs="hvc1.1.6.L93.B0"`
    return `video/${container}`
  }
  if (container === 'webm' || container === 'mkv') {
    const mimeBase = container === 'webm' ? 'video/webm' : 'video/x-matroska'
    if (codec === 'vp8') return `${mimeBase}; codecs="vp8"`
    if (codec === 'vp9') return `${mimeBase}; codecs="vp09.00.10.08"`
    if (codec === 'av1') return `${mimeBase}; codecs="av01.0.04M.08"`
    return mimeBase
  }
  return 'video/mp4'
}

export function validateSettings(settings: ClientExportSettings): {
  valid: boolean
  error?: string
} {
  if (settings.resolution.width <= 0 || settings.resolution.height <= 0) {
    return { valid: false, error: 'Invalid resolution' }
  }

  if (settings.fps <= 0 || settings.fps > 120) {
    return { valid: false, error: 'Invalid frame rate (must be 1-120)' }
  }

  if (settings.mode === 'audio') {
    if (!isAudioOnlyContainer(settings.container)) {
      return { valid: false, error: 'Audio export must use an audio-only container' }
    }
  } else {
    if (isAudioOnlyContainer(settings.container)) {
      return { valid: false, error: 'Video export must use a video container' }
    }

    if (!isVideoCodecCompatibleWithContainer(settings.codec, settings.container)) {
      return {
        valid: false,
        error: `Codec ${settings.codec} is not supported in ${settings.container.toUpperCase()}`,
      }
    }
  }

  if (settings.resolution.width % 2 !== 0) {
    settings.resolution.width = Math.round(settings.resolution.width / 2) * 2
  }
  if (settings.resolution.height % 2 !== 0) {
    settings.resolution.height = Math.round(settings.resolution.height / 2) * 2
  }

  return { valid: true }
}

export function estimateFileSize(settings: ClientExportSettings, durationSeconds: number): number {
  if (settings.mode === 'audio' || isAudioOnlyContainer(settings.container)) {
    const audioBits = (settings.audioBitrate ?? 192_000) * durationSeconds
    const totalBytes = audioBits / 8
    return Math.round(totalBytes * 1.05)
  }

  const videoBits = (settings.videoBitrate ?? 5_000_000) * durationSeconds
  const audioBits = (settings.audioBitrate ?? 192_000) * durationSeconds
  const totalBytes = (videoBits + audioBits) / 8

  return Math.round(totalBytes * 1.1)
}

export function getAudioBitrateForQuality(quality: ClientExportSettings['quality']): number {
  const bitrateMap: Record<ClientExportSettings['quality'], number> = {
    low: 96_000,
    medium: 192_000,
    high: 256_000,
    ultra: 320_000,
  }
  return bitrateMap[quality]
}

export function getVideoBitrateForQuality(quality: ExportSettings['quality']): number {
  return resolveVideoBitrate({
    codec: 'h264',
    quality,
    width: 1920,
    height: 1080,
    fps: 30,
  })
}

export { formatBytes } from '@/shared/utils/format-utils'
