import type { Rate } from '@/studio/time'

export type { Rate }
export type PreciseInputFormat = 'p010le' | 'gbrp10le' | 'rgba64le'
export type PreciseOutputFormat = 'p010le' | 'rgba64le'
export type PreciseExportFormatId = 'hevc-main10' | 'prores-422-hq' | 'h264-8bit' | 'hevc-8bit'

export interface ColourTags {
  readonly matrix: 'bt709' | 'bt470bg' | 'smpte170m' | 'bt2020nc' | 'unknown'
  readonly range: 'tv' | 'pc' | 'unknown'
  readonly transfer:
    | 'bt709'
    | 'smpte170m'
    | 'linear'
    | 'bt2020-10'
    | 'smpte2084'
    | 'arib-std-b67'
    | 'unknown'
  readonly primaries: 'bt709' | 'bt470bg' | 'smpte170m' | 'bt2020' | 'unknown'
}

export const NATIVE_FRAME_SCHEME = 'droneclean-frame'

export const NATIVE_ENCODE_SCHEME = 'droneclean-encode'

export const NATIVE_FRAME_READ_AHEAD = 3

export const NATIVE_JOB_ID_PATTERN = /^[A-Za-z0-9_-]{1,64}$/

const DECODE_ROUTE = 'decode'
const ENCODE_ROUTE = 'encode'

export const NATIVE_PROTOCOL_HEADERS: Readonly<Record<string, string>> = {
  'Content-Type': 'application/octet-stream',
  'Cache-Control': 'no-store',
  'Cross-Origin-Resource-Policy': 'cross-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
}

export interface ByteRange {
  readonly start: number
  readonly end: number
}

export type ByteRangeRequest =
  | { readonly kind: 'full' }
  | { readonly kind: 'partial'; readonly start: number; readonly end: number }
  | { readonly kind: 'unsatisfiable' }
  | { readonly kind: 'invalid'; readonly reason: string }

export function parseByteRange(header: string | null, totalBytes: number): ByteRangeRequest {
  if (header === null || header.trim() === '') return { kind: 'full' }

  const match = /^bytes=(\d*)-(\d*)$/.exec(header.trim())
  if (!match) {
    return { kind: 'invalid', reason: `not a single bytes range: ${JSON.stringify(header)}` }
  }

  const first = match[1] ?? ''
  const last = match[2] ?? ''
  if (first === '') {
    return last === ''
      ? { kind: 'invalid', reason: 'a bytes range needs a start or a suffix length' }
      : parseSuffixRange(last, totalBytes)
  }
  return parseFirstRange(first, last, totalBytes)
}

function parseSuffixRange(suffixLengthText: string, totalBytes: number): ByteRangeRequest {
  const suffixLength = Number(suffixLengthText)
  if (!Number.isSafeInteger(suffixLength) || suffixLength < 0) {
    return { kind: 'invalid', reason: `not a suffix length: ${suffixLengthText}` }
  }
  if (suffixLength === 0 || totalBytes === 0) return { kind: 'unsatisfiable' }
  return { kind: 'partial', start: Math.max(0, totalBytes - suffixLength), end: totalBytes - 1 }
}

function parseFirstRange(
  firstText: string,
  lastText: string,
  totalBytes: number,
): ByteRangeRequest {
  const start = Number(firstText)
  if (!Number.isSafeInteger(start) || start < 0) {
    return { kind: 'invalid', reason: `not a first position: ${firstText}` }
  }
  if (start >= totalBytes) return { kind: 'unsatisfiable' }
  if (lastText === '') return { kind: 'partial', start, end: totalBytes - 1 }

  const requestedEnd = Number(lastText)
  if (!Number.isSafeInteger(requestedEnd) || requestedEnd < start) {
    return { kind: 'invalid', reason: `not a last position after ${start}: ${lastText}` }
  }
  return { kind: 'partial', start, end: Math.min(requestedEnd, totalBytes - 1) }
}

export function contentRangeHeader(totalBytes: number, range: ByteRange | null): string {
  return range ? `bytes ${range.start}-${range.end}/${totalBytes}` : `bytes */${totalBytes}`
}

export function preciseFrameHeaders(
  totalBytes: number,
  range: ByteRange | null = null,
): Record<string, string> {
  const headers: Record<string, string> = {
    ...NATIVE_PROTOCOL_HEADERS,
    'Accept-Ranges': 'bytes',
    'Content-Length': String(range ? range.end - range.start + 1 : totalBytes),
  }
  if (range) headers['Content-Range'] = contentRangeHeader(totalBytes, range)
  return headers
}

export interface PreciseFrameRequest {
  readonly jobId: string
  readonly frameIndex: number
}

export type ParsedPreciseFrameUrl =
  | { readonly ok: true; readonly jobId: string; readonly frameIndex: number }
  | { readonly ok: false; readonly reason: string }

function assertJobId(jobId: string): void {
  if (!NATIVE_JOB_ID_PATTERN.test(jobId)) {
    throw new Error(`Invalid native media job id: ${JSON.stringify(jobId)}`)
  }
}

export function preciseFrameUrl(request: PreciseFrameRequest): string {
  assertJobId(request.jobId)
  if (!Number.isSafeInteger(request.frameIndex) || request.frameIndex < 0) {
    throw new Error(`Invalid decoded frame index: ${request.frameIndex}`)
  }
  return `${NATIVE_FRAME_SCHEME}://${DECODE_ROUTE}/${request.jobId}/${request.frameIndex}`
}

export function parsePreciseFrameUrl(href: string): ParsedPreciseFrameUrl {
  const url = parseProtocolUrl(href)
  if (!url.ok) return url
  if (url.url.protocol !== `${NATIVE_FRAME_SCHEME}:`) {
    return { ok: false, reason: `wrong scheme: ${url.url.protocol}` }
  }
  if (url.url.host !== DECODE_ROUTE) {
    return { ok: false, reason: `wrong route: ${url.url.host}` }
  }

  const segments = url.url.pathname.split('/').slice(1)
  if (segments.length !== 2) {
    return { ok: false, reason: 'a frame URL is /<jobId>/<frameIndex>' }
  }
  const [jobId = '', rawIndex = ''] = segments
  if (!NATIVE_JOB_ID_PATTERN.test(jobId)) {
    return { ok: false, reason: `invalid job id: ${JSON.stringify(jobId)}` }
  }
  if (!/^(0|[1-9]\d*)$/.test(rawIndex)) {
    return { ok: false, reason: `invalid frame index: ${JSON.stringify(rawIndex)}` }
  }

  const frameIndex = Number(rawIndex)
  if (!Number.isSafeInteger(frameIndex)) {
    return { ok: false, reason: `frame index out of range: ${rawIndex}` }
  }
  return { ok: true, jobId, frameIndex }
}

export function preciseReadbackUrl(jobId: string): string {
  assertJobId(jobId)
  return `${NATIVE_ENCODE_SCHEME}://${ENCODE_ROUTE}/${jobId}`
}

export type ParsedPreciseReadbackUrl =
  | { readonly ok: true; readonly jobId: string }
  | { readonly ok: false; readonly reason: string }

export function parsePreciseReadbackUrl(href: string): ParsedPreciseReadbackUrl {
  const url = parseProtocolUrl(href)
  if (!url.ok) return url
  if (url.url.protocol !== `${NATIVE_ENCODE_SCHEME}:`) {
    return { ok: false, reason: `wrong scheme: ${url.url.protocol}` }
  }
  if (url.url.host !== ENCODE_ROUTE) {
    return { ok: false, reason: `wrong route: ${url.url.host}` }
  }

  const segments = url.url.pathname.split('/').slice(1)
  if (segments.length !== 1) {
    return { ok: false, reason: 'a readback URL is /<jobId>' }
  }
  const [jobId = ''] = segments
  if (!NATIVE_JOB_ID_PATTERN.test(jobId)) {
    return { ok: false, reason: `invalid job id: ${JSON.stringify(jobId)}` }
  }
  return { ok: true, jobId }
}

type ParsedProtocolUrl =
  | { readonly ok: true; readonly url: URL }
  | { readonly ok: false; readonly reason: string }

function parseProtocolUrl(href: string): ParsedProtocolUrl {
  let url: URL
  try {
    url = new URL(href)
  } catch {
    return { ok: false, reason: `not a URL: ${JSON.stringify(href)}` }
  }
  return { ok: true, url }
}

export interface DecodeStartRequest {
  readonly jobId: string
  readonly file: string
  readonly startSeconds: number
  readonly frames: number
  readonly format: PreciseInputFormat
}

export interface DecodeStartReply {
  readonly width: number
  readonly height: number
  readonly rate: Rate
  readonly colour: ColourTags
  readonly format: PreciseInputFormat
  readonly frameBytes: number
}

export interface EncodeStartRequest {
  readonly jobId: string
  readonly path: string
  readonly format: PreciseExportFormatId
  readonly readback: PreciseOutputFormat
  readonly bitrate: number
  readonly fps: Rate
  readonly tags: ColourTags
  readonly width: number
  readonly height: number
}

export interface EncodeStartReply {
  readonly readback: PreciseOutputFormat
  readonly frameBytes: number
}

export interface EncodeReply {
  readonly framesWritten: number
  readonly path: string
}

export interface NativeProgress {
  readonly jobId: string
  readonly phase: 'decode' | 'encode'
  readonly framesDone: number
  readonly framesTotal: number
}

export interface CancelRequest {
  readonly jobId: string
}

export const NATIVE_MEDIA_CHANNELS = {
  decodeStart: 'native-media:decode.start',
  encodeStart: 'native-media:encode.start',
  cancel: 'native-media:cancel',
  progress: 'native-media:progress',
  capabilities: 'native-media:capabilities',
} as const

export type NativeMediaChannel = (typeof NATIVE_MEDIA_CHANNELS)[keyof typeof NATIVE_MEDIA_CHANNELS]
