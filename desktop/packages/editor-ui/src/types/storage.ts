export type MediaStorageType = 'handle' | 'workspace' | 'opfs' | 'path'

export interface MediaAttribution {
  provider: string
  author?: string
  authorUrl?: string
  sourceUrl?: string
  sourceId?: string
  license?: string
}

export interface MediaMetadata {
  id: string
  storageType: MediaStorageType
  fileHandle?: FileSystemFileHandle
  opfsPath?: string
  contentHash?: string
  fileLastModified?: number
  filePath?: string
  fileName: string
  fileSize: number
  mimeType: string
  droneModel?: string
  duration: number
  width: number
  height: number
  fps: number
  frameRateMetrics?: VideoFrameRateMetrics
  codec: string
  bitrate: number
  audioCodec?: string
  /** Channels of the audio stream (a video's embedded audio, or an audio file); absent on media imported before it was recorded. */
  audioChannels?: number
  audioCodecSupported?: boolean
  videoCodecSupported?: boolean
  previewAudioOpfsPath?: string
  previewAudioMimeType?: string
  previewAudioConformedAt?: number
  keyframeTimestamps?: number[]
  gopInterval?: number
  thumbnailId?: string
  tags: string[]
  attribution?: MediaAttribution
  aiCaptions?: Array<{
    timeSec: number
    text: string
    sceneData?: {
      caption?: string
      shotType?: string
      subjects?: string[]
      action?: string
      setting?: string
      lighting?: string
      timeOfDay?: string
      weather?: string
    }
    thumbRelPath?: string
    embedding?: number[]
    palette?: Array<{ l: number; a: number; b: number; weight: number }>
  }>
  createdAt: number
  updatedAt: number
}

export interface VideoFrameRateMetrics {
  underlyingFrameRate: number | null
  bestGuessFrameRate: number
  minFrameRate: number
  maxFrameRate: number
  averageFrameRate: number
  medianFrameRate: number
  frameRateIsConstant: boolean
  probedPacketCount: number
}

export interface ContentRecord {
  hash: string
  fileSize: number
  mimeType: string
  referenceCount: number
  createdAt: number
}

export interface ProjectMediaAssociation {
  projectId: string
  mediaId: string
  addedAt: number
}

export interface ThumbnailData {
  id: string
  mediaId: string
  blob: Blob
  timestamp: number
  width: number
  height: number
}

/**
 * The model a transcript was made with: an id the native engine offers (`AiBridge.models()`), or one of the browser
 * models of earlier versions (`parakeet-tdt-v3`, `whisper-tiny`, `whisper-small`, `whisper-large`) on old transcripts.
 */
export type MediaTranscriptModel = string

/** The precision a browser model ran with; only on transcripts made before the native engine. */
export type MediaTranscriptQuantization = 'hybrid' | 'fp32' | 'fp16' | 'q8' | 'q4'

export interface MediaTranscriptSegment {
  text: string
  start: number
  end: number
  words?: MediaTranscriptWord[]
}

/** A span of source media time in seconds. */
export interface MediaTranscriptSpan {
  start: number
  end: number
}

export interface MediaTranscriptWord {
  text: string
  start: number
  end: number
  confidence?: number
}

export interface MediaTranscript {
  id: string
  mediaId: string
  model: MediaTranscriptModel
  language?: string
  quantization?: MediaTranscriptQuantization
  text: string
  segments: MediaTranscriptSegment[]
  /**
   * Stretches where the audio is quiet, measured by the native engine when it transcribed the file. Absent on
   * transcripts made before it; pauses then fall back to the gaps between words.
   */
  silences?: MediaTranscriptSpan[]
  createdAt: number
  updatedAt: number
}

export interface WaveformData {
  id: string
  mediaId: string
  peaks: ArrayBuffer
  duration: number
  sampleRate: number
  channels: number
  createdAt: number
}

export interface WaveformMeta {
  id: string
  mediaId: string
  kind: 'meta'
  sampleRate: number
  totalSamples: number
  binCount: number
  binDurationSec: number
  duration: number
  channels: number
  stereo?: boolean
  createdAt: number
}

export interface WaveformBin {
  id: string
  mediaId: string
  kind: 'bin'
  binIndex: number
  peaks: ArrayBuffer
  samples: number
  createdAt?: number
}

export type WaveformRecord = WaveformData | WaveformMeta | WaveformBin

export interface DecodedPreviewAudioMeta {
  id: string
  mediaId: string
  kind: 'meta'
  sampleRate: number
  totalFrames: number
  binCount: number
  binDurationSec: number
  createdAt: number
}

export interface DecodedPreviewAudioBin {
  id: string
  mediaId: string
  kind: 'bin'
  binIndex: number
  left: ArrayBuffer
  right: ArrayBuffer
  frames: number
  sampleRate?: number
  createdAt?: number
}

export type DecodedPreviewAudio = DecodedPreviewAudioMeta | DecodedPreviewAudioBin

export interface GifFrameData {
  id: string
  mediaId: string
  frames: Blob[]
  durations: number[]
  totalDuration: number
  width: number
  height: number
  frameCount: number
  createdAt: number
}
