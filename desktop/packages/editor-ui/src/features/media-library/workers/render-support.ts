import { createLogger } from '@/shared/logging/logger'
import { clampPacketToTimeline } from '../utils/audio-packet-timeline'

const logger = createLogger('RenderSupport')

export type Mediabunny = typeof import('mediabunny')
export type InputInstance = InstanceType<Mediabunny['Input']>
export type OutputInstance = InstanceType<Mediabunny['Output']>
export type VideoSampleInstance = InstanceType<Mediabunny['VideoSample']>
export type VideoSampleSourceInstance = InstanceType<Mediabunny['VideoSampleSource']>
type EncodedPacketInstance = InstanceType<Mediabunny['EncodedPacket']>
type EncodedAudioPacketSourceInstance = InstanceType<Mediabunny['EncodedAudioPacketSource']>

export class Cancelled extends Error {
  constructor() {
    super('cancelled')
    this.name = 'Cancelled'
  }
}

export class CancellationRegistry {
  private readonly cancelled = new Set<string>()

  cancel(jobId: string): void {
    this.cancelled.add(jobId)
  }

  clear(jobId: string): void {
    this.cancelled.delete(jobId)
  }

  isCancelled(jobId: string): boolean {
    return this.cancelled.has(jobId)
  }

  throwIfCancelled(jobId: string): void {
    if (this.cancelled.has(jobId)) throw new Cancelled()
  }
}

export class EncodeQueue {
  private pending: Promise<void> | null = null
  private encoded = 0

  constructor(private readonly source: VideoSampleSourceInstance) {}

  get count(): number {
    return this.encoded
  }

  async add(sample: VideoSampleInstance): Promise<void> {
    const previous = this.pending
    this.pending = this.source.add(sample).finally(() => sample.close())
    this.encoded++
    if (previous) await previous
  }

  async drain(): Promise<void> {
    await this.pending
    this.pending = null
  }
}

interface AudioStream {
  readonly source: EncodedAudioPacketSourceInstance
  readonly packets: AsyncGenerator<EncodedPacketInstance>
}

class AudioCopier {
  private nextPacket: EncodedPacketInstance | null = null
  private meta: EncodedAudioChunkMetadata | undefined

  private stream: AudioStream | null

  private constructor(stream: AudioStream | null, decoderConfig: AudioDecoderConfig | null) {
    this.stream = stream
    this.meta = decoderConfig ? { decoderConfig } : undefined
  }

  static inert(): AudioCopier {
    return new AudioCopier(null, null)
  }

  static enabled(stream: AudioStream, decoderConfig: AudioDecoderConfig | null): AudioCopier {
    return new AudioCopier(stream, decoderConfig)
  }

  async pumpUntil(timestamp: number): Promise<void> {
    const stream = this.stream
    if (!stream) return

    for (;;) {
      this.nextPacket ??= (await stream.packets.next()).value ?? null
      const packet = this.nextPacket
      if (!packet) {
        this.stream = null
        return
      }
      if (packet.timestamp > timestamp) return
      this.nextPacket = null

      const clamped = clampPacketToTimeline(packet)
      if (!clamped) continue

      await stream.source.add(clamped, this.meta)
      this.meta = undefined
    }
  }

  async drain(): Promise<void> {
    await this.pumpUntil(Number.POSITIVE_INFINITY)
  }
}

export async function setupAudioCopy(
  mb: Mediabunny,
  input: InputInstance,
  output: OutputInstance,
): Promise<AudioCopier> {
  const track = await input.getPrimaryAudioTrack()
  const codec = track?.codec
  if (!track || !codec || !output.format.getSupportedAudioCodecs().includes(codec)) {
    if (track) {
      logger.warn('Dropping audio: MP4 cannot carry this codec verbatim', { codec })
    }
    return AudioCopier.inert()
  }

  const source = new mb.EncodedAudioPacketSource(codec)
  output.addAudioTrack(source)
  const packets = new mb.EncodedPacketSink(track).packets()
  return AudioCopier.enabled({ source, packets }, await track.getDecoderConfig())
}

export async function getSourceBlobFromOpfs(path: string, mimeType?: string): Promise<Blob> {
  const root = await navigator.storage.getDirectory()
  const parts = path.split('/').filter(Boolean)
  if (parts.length === 0) throw new Error('Invalid OPFS source path')

  let dir = root
  for (let i = 0; i < parts.length - 1; i++) {
    dir = await dir.getDirectoryHandle(parts[i]!)
  }
  const fileHandle = await dir.getFileHandle(parts[parts.length - 1]!)
  const file = await fileHandle.getFile()
  return !mimeType || file.type ? file : new Blob([file], { type: mimeType })
}

export class OpfsScratch {
  constructor(private readonly directory: string) {}

  private async dir(): Promise<FileSystemDirectoryHandle> {
    const root = await navigator.storage.getDirectory()
    return root.getDirectoryHandle(this.directory, { create: true })
  }

  async createWritable(jobId: string): Promise<FileSystemWritableFileStream> {
    const handle = await (await this.dir()).getFileHandle(`${jobId}.mp4`, { create: true })
    return handle.createWritable()
  }

  async remove(jobId: string): Promise<void> {
    try {
      await (await this.dir()).removeEntry(`${jobId}.mp4`)
    } catch {
      // Nothing to clean up.
    }
  }
}

export function medianFps(gaps: number[], fallback: number): number {
  if (gaps.length === 0) return fallback
  const sorted = [...gaps].sort((a, b) => a - b)
  const mid = sorted.length >> 1
  const gap = sorted.length % 2 === 0 ? (sorted[mid - 1]! + sorted[mid]!) / 2 : sorted[mid]!
  return gap > 0 ? 1 / gap : fallback
}

export function createRenderCanvas(width: number, height: number) {
  const canvas = new OffscreenCanvas(width, height)
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  if (!ctx) throw new Error(`Failed to acquire 2D context for a ${width}x${height} render`)
  return { canvas, ctx }
}

const KEYFRAME_INTERVAL_SECONDS = 2
const STREAM_CHUNK_SIZE_BYTES = 4 * 1024 * 1024

interface VideoEncodeSettings {
  bitrate: InstanceType<Mediabunny['Quality']>
  latencyMode: 'quality' | 'realtime'
}

type EncodableCodec = 'hevc' | 'avc' | 'vp9' | 'av1'

const CODEC_PREFERENCE: readonly EncodableCodec[] = ['hevc', 'avc', 'vp9', 'av1']

function addVideoTrack(
  mb: Mediabunny,
  output: OutputInstance,
  codec: EncodableCodec,
  settings: VideoEncodeSettings,
  frameRate: number,
): VideoSampleSourceInstance {
  const source = new mb.VideoSampleSource({
    codec,
    bitrate: settings.bitrate,
    latencyMode: settings.latencyMode,
    keyFrameInterval: KEYFRAME_INTERVAL_SECONDS,
  })
  output.addVideoTrack(source, { frameRate })
  return source
}

async function canEncodeFrame(
  mb: Mediabunny,
  codec: EncodableCodec,
  settings: VideoEncodeSettings,
  frame: { width: number; height: number; fps: number },
  canvas: OffscreenCanvas,
): Promise<boolean> {
  const output = new mb.Output({
    format: new mb.Mp4OutputFormat({ fastStart: false }),
    target: new mb.NullTarget(),
  })
  const source = addVideoTrack(mb, output, codec, settings, frame.fps)

  const sample = new mb.VideoSample(canvas, { timestamp: 0, duration: 1 / frame.fps })
  try {
    await output.start()
    await source.add(sample)
    return true
  } catch {
    return false
  } finally {
    sample.close()
    await output.cancel()
  }
}

async function pickCodec(
  mb: Mediabunny,
  format: InstanceType<Mediabunny['Mp4OutputFormat']>,
  settings: VideoEncodeSettings,
  frame: { width: number; height: number; fps: number },
): Promise<EncodableCodec> {
  const containable = new Set<string>(format.getSupportedVideoCodecs())
  const candidates = CODEC_PREFERENCE.filter((codec) => containable.has(codec))
  const { canvas, ctx } = createRenderCanvas(frame.width, frame.height)
  ctx.fillStyle = '#000'
  ctx.fillRect(0, 0, frame.width, frame.height)

  try {
    for (const codec of candidates) {
      if (await canEncodeFrame(mb, codec, settings, frame, canvas)) return codec
    }
  } finally {
    canvas.width = 1
    canvas.height = 1
  }
  throw new Error(
    `This browser cannot encode ${frame.width}x${frame.height} video with any of: ${candidates.join(', ')}.`,
  )
}

export async function createMp4Encoder(
  mb: Mediabunny,
  writable: FileSystemWritableFileStream,
  frame: { width: number; height: number; fps: number },
) {
  const settings: VideoEncodeSettings = {
    bitrate: mb.QUALITY_HIGH,
    latencyMode: 'quality',
  }
  const format = new mb.Mp4OutputFormat({ fastStart: false })
  const codec = await pickCodec(mb, format, settings, frame)
  logger.info('Encoding render output', { codec, width: frame.width, height: frame.height })

  const output = new mb.Output({
    format,
    target: new mb.StreamTarget(writable, { chunked: true, chunkSize: STREAM_CHUNK_SIZE_BYTES }),
  })
  const videoSource = addVideoTrack(mb, output, codec, settings, frame.fps)
  return { output, videoSource, codec }
}

export function displaySize(
  squarePixelWidth: number,
  squarePixelHeight: number,
  rotation: number,
): { width: number; height: number } {
  const upright = rotation % 180 === 0
  return {
    width: upright ? squarePixelWidth : squarePixelHeight,
    height: upright ? squarePixelHeight : squarePixelWidth,
  }
}

export async function openVideoSource(
  mb: Mediabunny,
  sourceInput: Blob | string,
): Promise<{
  input: InputInstance
  sink: InstanceType<Mediabunny['VideoSampleSink']>
  totalSeconds: number
  width: number
  height: number
}> {
  const input = new mb.Input({
    source: typeof sourceInput === 'string' ? new mb.UrlSource(sourceInput) : new mb.BlobSource(sourceInput),
    formats: [mb.MP4, mb.QTFF, mb.WEBM, mb.MATROSKA],
  })
  try {
    const videoTrack = await input.getPrimaryVideoTrack()
    if (!videoTrack) throw new Error('Source has no video track')

    const [squarePixelWidth, squarePixelHeight, rotation, totalSeconds] = await Promise.all([
      videoTrack.getSquarePixelWidth(),
      videoTrack.getSquarePixelHeight(),
      videoTrack.getRotation(),
      input.computeDuration(),
    ])
    const { width, height } = displaySize(squarePixelWidth, squarePixelHeight, rotation)
    if (!(width > 0) || !(height > 0)) {
      throw new Error(`Source reported an unusable frame size of ${width}x${height}`)
    }

    return { input, sink: new mb.VideoSampleSink(videoTrack), totalSeconds, width, height }
  } catch (error) {
    input.dispose()
    throw error
  }
}
