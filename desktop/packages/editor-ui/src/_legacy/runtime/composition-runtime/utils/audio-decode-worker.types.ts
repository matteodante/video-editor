import type { ObjectUrlSourceMetadata } from '@/_legacy/infrastructure/browser/object-url-registry'

export interface AudioDecodeRequest {
  type: 'decode'
  requestId: string
  mediaId: string
  src: string | Blob
  sourceMetadata?: ObjectUrlSourceMetadata | null
  fallbackBlob?: Blob | null
  binDurationSec: number
  storageSampleRate: number
  workspaceRoot?: string | null
}

export interface AudioDecodeWindowRequest {
  type: 'decode-window'
  requestId: string
  mediaId: string
  src: string | Blob
  sourceMetadata?: ObjectUrlSourceMetadata | null
  fallbackBlob?: Blob | null
  startTime: number
  durationSeconds: number
  storageSampleRate: number
  mode?: 'targeted' | 'sequential'
}

export interface AudioAssembleBinsRequest {
  type: 'assemble-bins'
  requestId: string
  totalFrames: number
  bins: { frames: number; left: ArrayBuffer; right: ArrayBuffer }[]
}

export type AudioDecodeWorkerMessage =
  | AudioDecodeRequest
  | AudioDecodeWindowRequest
  | AudioAssembleBinsRequest

export interface AudioDecodeBinResponse {
  type: 'bin'
  requestId: string
  binIndex: number
  frames: number
  sampleRate: number
  left: ArrayBuffer
  right: ArrayBuffer
}

export interface AudioDecodeCompleteResponse {
  type: 'complete'
  requestId: string
  totalBins: number
}

export interface AudioDecodeWindowResponse {
  type: 'window'
  requestId: string
  startTime: number
  frames: number
  sampleRate: number
  left: ArrayBuffer
  right: ArrayBuffer
}

export interface AudioAssembledResponse {
  type: 'assembled'
  requestId: string
  frames: number
  left: ArrayBuffer
  right: ArrayBuffer
}

export interface AudioDecodeErrorResponse {
  type: 'error'
  requestId: string
  error: string
}

export type AudioDecodeWorkerResponse =
  | AudioDecodeBinResponse
  | AudioDecodeCompleteResponse
  | AudioDecodeWindowResponse
  | AudioAssembledResponse
  | AudioDecodeErrorResponse
