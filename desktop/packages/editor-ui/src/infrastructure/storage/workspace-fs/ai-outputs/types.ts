import type { MediaCaption } from '@/infrastructure/analysis/media-tagger'
import type {
  MediaTranscript,
  MediaTranscriptModel,
  MediaTranscriptQuantization,
  MediaTranscriptSegment,
  MediaTranscriptSpan,
} from '@/types/storage'

export type AiOutputKind = 'transcript' | 'captions' | 'scenes'

export interface AiOutputPayloads {
  transcript: TranscriptPayload
  captions: CaptionsPayload
  scenes: ScenesPayload
}

export const AI_OUTPUT_SCHEMA_VERSION = 1

export interface AiOutput<K extends AiOutputKind> {
  schemaVersion: typeof AI_OUTPUT_SCHEMA_VERSION
  kind: K
  mediaId: string
  service: string
  model: string
  params: Record<string, unknown>
  createdAt: number
  updatedAt: number
  data: AiOutputPayloads[K]
}

export interface TranscriptPayload {
  language?: string
  quantization?: MediaTranscriptQuantization
  modelVariant: MediaTranscriptModel
  text: string
  segments: MediaTranscriptSegment[]
  silences?: MediaTranscriptSpan[]
}

export type CaptionsPayload = {
  sampleIntervalSec?: number
  embeddingModel?: string
  embeddingDim?: number
  imageEmbeddingModel?: string
  imageEmbeddingDim?: number
  contentHash?: string
  captions: MediaCaption[]
}

export interface SceneCutPayload {
  time: number
  score: number
  confidence: number
  type: 'cut'
  metrics: unknown
  verified?: boolean
}

export interface ScenesPayload {
  method: 'histogram' | 'adaptive'
  detectorVersion: number
  sampleIntervalMs?: number
  verificationModel?: string
  cuts: SceneCutPayload[]
}

export function transcriptFromLegacy(record: MediaTranscript): AiOutput<'transcript'> {
  return {
    schemaVersion: AI_OUTPUT_SCHEMA_VERSION,
    kind: 'transcript',
    mediaId: record.mediaId,
    service: 'whisper',
    model: record.model,
    params: { quantization: record.quantization, language: record.language },
    createdAt: record.createdAt,
    updatedAt: record.updatedAt ?? record.createdAt,
    data: {
      language: record.language,
      quantization: record.quantization,
      modelVariant: record.model,
      text: record.text,
      segments: record.segments,
      ...(record.silences ? { silences: record.silences } : {}),
    },
  }
}

export function transcriptToLegacy(envelope: AiOutput<'transcript'>): MediaTranscript {
  return {
    id: envelope.mediaId,
    mediaId: envelope.mediaId,
    model: envelope.data.modelVariant,
    language: envelope.data.language,
    quantization: envelope.data.quantization,
    text: envelope.data.text,
    segments: envelope.data.segments,
    ...(envelope.data.silences ? { silences: envelope.data.silences } : {}),
    createdAt: envelope.createdAt,
    updatedAt: envelope.updatedAt,
  }
}
