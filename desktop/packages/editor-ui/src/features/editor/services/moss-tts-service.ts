import { supportsMossCache } from '@/shared/utils/moss-cache'
import { featureEnabled } from '@/shared/utils/host-policy'
import { createLogger } from '@/shared/logging/logger'
import { sanitizeAiOutputFileNameSegment } from '@/shared/utils/ai-output-filename'
import {
  LOCAL_INFERENCE_UNLOADED_MESSAGE,
  localInferenceRuntimeRegistry,
  useLocalInferenceStore,
} from '@/shared/state/local-inference'
import { validateTtsGenerateRequest } from './tts-generate-validation'

const logger = createLogger('MossTtsService')

const HOST_SOURCE = 'freecut-moss-tts-worker'
const CLIENT_SOURCE = 'freecut-moss-tts-client'
const WORKER_PATH = '/moss-tts/moss_tts.worker.js'
const MODEL_KEY = 'nano-zh'
const MODEL_LABEL = 'Multilingual Nano'
const ESTIMATED_BYTES = 785_000_000
const THREAD_COUNT = 4

interface SerializedAudioChunk {
  sampleRate: number
  channels: number
  isPause?: boolean
  buffers: ArrayBuffer[]
}

interface ProgressInfo {
  type: 'progress'
  requestId: string
  stage?: string
  fraction?: number
}

interface ResponseInfo {
  type: 'response'
  requestId: string
  ok: boolean
  error?: string
  data?: {
    status?: string
    audioChunks?: SerializedAudioChunk[]
    textChunkCount?: number
    downloaded?: boolean
    removed?: boolean
  }
}

interface ReadyInfo {
  type: 'ready'
}

interface GenerateSpeechOptions {
  text: string
  voice: MossTtsVoice
  speed: number
  onProgress?: (stage: string, fraction?: number) => void
  signal?: AbortSignal
}

interface PendingRequest<T> {
  onProgress?: (stage: string, fraction?: number) => void
  reject: (reason?: unknown) => void
  resolve: (value: T) => void
}

export const MOSS_TTS_VOICE_OPTIONS = [
  { value: 'Junhao', label: 'Junhao (ZH, M)' },
  { value: 'Zhiming', label: 'Zhiming (ZH, M)' },
  { value: 'Weiguo', label: 'Weiguo (ZH, M)' },
  { value: 'Xiaoyu', label: 'Xiaoyu (ZH, F)' },
  { value: 'Yuewen', label: 'Yuewen (ZH, F)' },
  { value: 'Lingyu', label: 'Lingyu (ZH, F)' },
  { value: 'Trump', label: 'Trump (EN, M)' },
  { value: 'Ava', label: 'Ava (EN, F)' },
  { value: 'Bella', label: 'Bella (EN, F)' },
  { value: 'Adam', label: 'Adam (EN, M)' },
  { value: 'Nathan', label: 'Nathan (EN, M)' },
  { value: 'Soyo', label: 'Soyo (JA, F)' },
  { value: 'Saki', label: 'Saki (JA, F)' },
  { value: 'Mortis', label: 'Mortis (JA, F)' },
  { value: 'Umiri', label: 'Umiri (JA, F)' },
  { value: 'Mei', label: 'Mei (JA, F)' },
  { value: 'Anon', label: 'Anon (JA, F)' },
  { value: 'Arisa', label: 'Arisa (JA, F)' },
] as const

export type MossTtsVoice = (typeof MOSS_TTS_VOICE_OPTIONS)[number]['value']

export const MOSS_TTS_SUPPORTED_LANGUAGES = [
  'Chinese',
  'English',
  'Japanese',
  'Korean',
  'Spanish',
  'French',
  'German',
  'Italian',
  'Hungarian',
  'Russian',
  'Persian',
  'Arabic',
  'Polish',
  'Portuguese',
  'Czech',
  'Danish',
  'Swedish',
  'Greek',
  'Turkish',
] as const

function createOutputFileName(text: string, voice: MossTtsVoice): string {
  const timestamp = new Date().toISOString().replace(/[:.]/g, '-')
  return `ai-tts-${sanitizeAiOutputFileNameSegment(text, 'speech')}-${sanitizeAiOutputFileNameSegment(voice, 'speech')}-moss-${timestamp}.wav`
}

function concatFloat32Arrays(chunks: Float32Array[]): Float32Array {
  const totalLength = chunks.reduce((sum, chunk) => sum + chunk.length, 0)
  const merged = new Float32Array(totalLength)
  let offset = 0

  for (const chunk of chunks) {
    merged.set(chunk, offset)
    offset += chunk.length
  }

  return merged
}

function mergeChunkChannels(audioChunks: SerializedAudioChunk[]): {
  channels: Float32Array[]
  sampleRate: number
} {
  let sampleRate = 0
  let channelCount = 0
  const mergedChunks: Float32Array[][] = []

  for (const chunk of audioChunks) {
    const chunkChannels = chunk.buffers.map((buffer) => new Float32Array(buffer))
    if (chunkChannels.length === 0) {
      continue
    }

    if (sampleRate === 0) {
      sampleRate = chunk.sampleRate
    }

    if (channelCount === 0) {
      channelCount = chunk.channels || chunkChannels.length
      for (let index = 0; index < channelCount; index += 1) {
        mergedChunks.push([])
      }
    }

    const fallbackLength = chunkChannels[0]?.length ?? 0
    for (let channelIndex = 0; channelIndex < channelCount; channelIndex += 1) {
      mergedChunks[channelIndex]?.push(
        chunkChannels[channelIndex] ?? new Float32Array(fallbackLength),
      )
    }
  }

  return {
    channels: mergedChunks.map((channelChunks) => concatFloat32Arrays(channelChunks)),
    sampleRate,
  }
}

function createFloat32WavBlob(channels: Float32Array[], sampleRate: number): Blob {
  const channelCount = channels.length
  const frameCount = channels[0]?.length ?? 0
  const bytesPerSample = 4
  const blockAlign = channelCount * bytesPerSample
  const dataSize = frameCount * blockAlign
  const header = new ArrayBuffer(44)
  const view = new DataView(header)

  const writeString = (offset: number, value: string) => {
    for (let index = 0; index < value.length; index += 1) {
      view.setUint8(offset + index, value.charCodeAt(index))
    }
  }

  writeString(0, 'RIFF')
  view.setUint32(4, 36 + dataSize, true)
  writeString(8, 'WAVE')
  writeString(12, 'fmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 3, true)
  view.setUint16(22, channelCount, true)
  view.setUint32(24, sampleRate, true)
  view.setUint32(28, sampleRate * blockAlign, true)
  view.setUint16(32, blockAlign, true)
  view.setUint16(34, 32, true)
  writeString(36, 'data')
  view.setUint32(40, dataSize, true)

  const interleaved = new Float32Array(frameCount * channelCount)
  for (let frameIndex = 0; frameIndex < frameCount; frameIndex += 1) {
    for (let channelIndex = 0; channelIndex < channelCount; channelIndex += 1) {
      interleaved[frameIndex * channelCount + channelIndex] =
        channels[channelIndex]?.[frameIndex] ?? 0
    }
  }

  return new Blob([header, interleaved.buffer], { type: 'audio/wav' })
}

function getAudioDurationSeconds(channels: Float32Array[], sampleRate: number): number {
  const frameCount = channels[0]?.length ?? 0
  return sampleRate > 0 ? frameCount / sampleRate : 0
}

function applyPlaybackSpeed(channels: Float32Array[], speed: number): Float32Array[] {
  const normalizedSpeed = Number.isFinite(speed) ? Math.min(2, Math.max(0.5, speed)) : 1
  if (Math.abs(normalizedSpeed - 1) < 0.001) {
    return channels
  }

  return channels.map((channel) => {
    if (channel.length <= 1) {
      return channel
    }

    const outputLength = Math.max(1, Math.floor((channel.length - 1) / normalizedSpeed) + 1)
    const output = new Float32Array(outputLength)

    for (let index = 0; index < outputLength; index += 1) {
      const sourcePosition = index * normalizedSpeed
      const baseIndex = Math.floor(sourcePosition)
      const nextIndex = Math.min(channel.length - 1, baseIndex + 1)
      const fraction = sourcePosition - baseIndex
      const start = channel[baseIndex] ?? 0
      const end = channel[nextIndex] ?? start
      output[index] = start + (end - start) * fraction
    }

    return output
  })
}

export function getMossTtsVoiceOption(voice: MossTtsVoice): { value: MossTtsVoice; label: string } {
  return (
    MOSS_TTS_VOICE_OPTIONS.find((option) => option.value === voice) ?? {
      value: voice,
      label: voice,
    }
  )
}

class MossTtsService {
  private readonly runtimeFeature = 'tts'
  private readonly runtimeFeatureLabel = 'MOSS TTS'
  private activeJobs = 0
  private generationChain: Promise<void> | null = null
  private pendingRequests = new Map<string, PendingRequest<ResponseInfo['data']>>()
  private worker: Worker | null = null
  private workerReadyPromise: Promise<void> | null = null
  private preparedPromise: Promise<void> | null = null
  private preparedEpoch: number | null = null
  private epoch = 0

  isSupported(): boolean {
    if (!featureEnabled('moss-tts')) return false
    return (
      typeof window !== 'undefined' &&
      typeof document !== 'undefined' &&
      typeof navigator !== 'undefined' &&
      supportsMossCache()
    )
  }

  private getRuntimeId(): string {
    return 'moss-tts:nano'
  }

  private upsertRuntime(
    state: 'loading' | 'running' | 'ready' | 'error',
    errorMessage?: string,
  ): void {
    const runtimeId = this.getRuntimeId()
    const existing = useLocalInferenceStore.getState().runtimesById[runtimeId]
    const now = Date.now()

    if (existing) {
      localInferenceRuntimeRegistry.updateRuntime(runtimeId, {
        feature: this.runtimeFeature,
        featureLabel: this.runtimeFeatureLabel,
        modelKey: MODEL_KEY,
        modelLabel: MODEL_LABEL,
        backend: 'wasm',
        state,
        estimatedBytes: ESTIMATED_BYTES,
        activeJobs: this.activeJobs,
        unloadable: true,
        errorMessage,
        lastUsedAt: now,
      })
      return
    }

    localInferenceRuntimeRegistry.registerRuntime(
      {
        id: runtimeId,
        feature: this.runtimeFeature,
        featureLabel: this.runtimeFeatureLabel,
        modelKey: MODEL_KEY,
        modelLabel: MODEL_LABEL,
        backend: 'wasm',
        state,
        estimatedBytes: ESTIMATED_BYTES,
        activeJobs: this.activeJobs,
        loadedAt: now,
        lastUsedAt: now,
        unloadable: true,
        errorMessage,
      },
      {
        unload: () => this.unload(),
      },
    )
  }

  private incrementJobs(): void {
    this.activeJobs += 1
    this.upsertRuntime('running')
  }

  private decrementJobs(): void {
    this.activeJobs = Math.max(0, this.activeJobs - 1)
    this.upsertRuntime('ready')
  }

  private readonly handleWorkerMessage = (
    event: MessageEvent<ReadyInfo | ProgressInfo | ResponseInfo>,
  ) => {
    const payload = event.data
    if (!payload || (payload as { source?: string }).source !== HOST_SOURCE) {
      return
    }

    if (payload.type === 'ready') {
      this.workerReadyResolver?.()
      return
    }

    if ('requestId' in payload) {
      const request = this.pendingRequests.get(payload.requestId)
      if (!request) {
        return
      }

      if (payload.type === 'progress') {
        request.onProgress?.(payload.stage || 'Preparing MOSS Nano...', payload.fraction)
        return
      }

      this.pendingRequests.delete(payload.requestId)

      if (payload.ok) {
        request.resolve(payload.data)
      } else {
        request.reject(new Error(payload.error || 'MOSS TTS request failed.'))
      }
    }
  }

  private workerReadyResolver: ((error?: Error) => void) | null = null

  private async ensureWorkerLoaded(onProgress?: (stage: string) => void): Promise<void> {
    if (this.workerReadyPromise) {
      return this.workerReadyPromise
    }

    if (!this.isSupported()) {
      throw new Error('Browser-managed storage is not available in this browser.')
    }

    onProgress?.('Starting MOSS worker...')

    const worker = new Worker(WORKER_PATH)
    this.worker = worker
    this.workerReadyPromise = new Promise<void>((resolve, reject) => {
      const timeoutId = window.setTimeout(() => {
        this.resetWorker(new Error('Timed out while starting the MOSS worker.'))
      }, 30_000)
      this.workerReadyResolver = (error) => {
        window.clearTimeout(timeoutId)
        this.workerReadyResolver = null
        if (error) reject(error)
        else resolve()
      }
      worker.addEventListener('message', this.handleWorkerMessage)
      worker.addEventListener('error', this.handleWorkerError)
      worker.addEventListener('messageerror', this.handleWorkerError)
    })
    return this.workerReadyPromise
  }

  private readonly handleWorkerError = () => {
    this.resetWorker(new Error('MOSS TTS worker failed.'))
  }

  private resetWorker(error: Error): void {
    this.epoch++
    this.workerReadyResolver?.(error)
    this.workerReadyPromise = null
    this.preparedPromise = null
    this.preparedEpoch = null
    this.generationChain = null
    this.activeJobs = 0
    for (const request of this.pendingRequests.values()) request.reject(error)
    this.pendingRequests.clear()
    if (this.worker) {
      this.worker.removeEventListener('message', this.handleWorkerMessage)
      this.worker.removeEventListener('error', this.handleWorkerError)
      this.worker.removeEventListener('messageerror', this.handleWorkerError)
      this.worker.terminate()
      this.worker = null
    }
    localInferenceRuntimeRegistry.unregisterRuntime(this.getRuntimeId())
  }

  private async requestWorker(
    action: 'warmup' | 'synthesize' | 'dispose' | 'status' | 'cleanup' | 'cancel',
    payload: Record<string, unknown>,
    onProgress?: (stage: string, fraction?: number) => void,
    signal?: AbortSignal,
  ): Promise<ResponseInfo['data']> {
    const epoch = this.epoch
    await this.ensureWorkerLoaded(onProgress)
    if (epoch !== this.epoch) throw new Error(LOCAL_INFERENCE_UNLOADED_MESSAGE)

    if (signal?.aborted) {
      throw new DOMException('MOSS TTS download cancelled.', 'AbortError')
    }

    const requestId = crypto.randomUUID()
    if (!this.worker) {
      throw new Error('MOSS worker is not available.')
    }

    return new Promise<ResponseInfo['data']>((resolve, reject) => {
      const timeout = window.setTimeout(() => {
        this.resetWorker(new Error(`Timed out during MOSS TTS ${action}.`))
      }, action === 'warmup' ? 30 * 60_000 : 5 * 60_000)
      const abortDownload = () => {
        this.worker?.postMessage({
          source: CLIENT_SOURCE,
          action: 'cancel',
          targetRequestId: requestId,
          requestId: crypto.randomUUID(),
        })
      }
      signal?.addEventListener('abort', abortDownload, { once: true })

      const settle = <T>(callback: (value: T) => void) => (value: T) => {
        window.clearTimeout(timeout)
        signal?.removeEventListener('abort', abortDownload)
        callback(value)
      }

      this.pendingRequests.set(requestId, {
        resolve: settle(resolve),
        reject: settle(reject),
        onProgress,
      })

      try {
        this.worker?.postMessage({ source: CLIENT_SOURCE, action, requestId, threadCount: THREAD_COUNT, ...payload })
      } catch {
        this.handleWorkerError()
      }
    })
  }

  async isModelCached(): Promise<boolean> {
    if (!featureEnabled('moss-tts')) return false
    if (!this.isSupported()) return false
    if (this.preparedEpoch === this.epoch) return true

    try {
      const data = await this.requestWorker('status', {})
      return data?.downloaded === true
    } catch {
      return false
    }
  }

  private async cleanupPartialModel(): Promise<void> {
    try {
      await this.requestWorker('cleanup', {})
    } catch (error) {
      logger.warn('Failed to remove the partial MOSS model after cancelling', error)
    }
  }

  private async ensurePrepared(
    onProgress?: (stage: string, fraction?: number) => void,
    signal?: AbortSignal,
  ): Promise<void> {
    if (this.preparedPromise) {
      return this.preparedPromise
    }

    const epoch = this.epoch
    this.upsertRuntime('loading')
    this.preparedPromise = this.requestWorker('warmup', {}, onProgress, signal)
      .then(() => {
        if (epoch === this.epoch) {
          this.preparedEpoch = epoch
          this.upsertRuntime('ready')
        }
      })
      .catch((error) => {
        if (epoch !== this.epoch) throw error
        this.preparedPromise = null
        if (signal?.aborted) {
          localInferenceRuntimeRegistry.unregisterRuntime(this.getRuntimeId())
          throw new DOMException('MOSS TTS download cancelled.', 'AbortError')
        }
        const message = error instanceof Error ? error.message : String(error)
        this.upsertRuntime('error', message)
        throw error
      })

    return this.preparedPromise
  }

  private async withGenerationLock<T>(task: () => Promise<T>): Promise<T> {
    const epoch = this.epoch
    const previous = this.generationChain ?? Promise.resolve()
    let releaseCurrent = () => {}
    const current = new Promise<void>((resolve) => {
      releaseCurrent = resolve
    })
    const queued = previous.then(() => current)
    this.generationChain = queued

    await previous

    try {
      if (epoch !== this.epoch) throw new Error(LOCAL_INFERENCE_UNLOADED_MESSAGE)
      return await task()
    } finally {
      releaseCurrent()
      if (this.generationChain === queued) {
        this.generationChain = null
      }
    }
  }

  async unload(): Promise<void> {
    this.resetWorker(new Error(LOCAL_INFERENCE_UNLOADED_MESSAGE))
  }

  private abortError(): DOMException {
    return new DOMException('MOSS TTS download cancelled.', 'AbortError')
  }

  private throwIfAborted(signal: AbortSignal | undefined): void {
    if (signal?.aborted) {
      throw this.abortError()
    }
  }

  private async prepareForSpeech(
    epoch: number,
    onProgress?: (stage: string, fraction?: number) => void,
    signal?: AbortSignal,
  ): Promise<void> {
    try {
      await this.ensurePrepared(onProgress, signal)
    } catch (error) {
      if (epoch === this.epoch && this.worker) await this.cleanupPartialModel()
      if (signal?.aborted) {
        throw this.abortError()
      }
      throw error
    }
  }

  private createSpeechResult(
    response: ResponseInfo['data'],
    text: string,
    voice: MossTtsVoice,
    speed: number,
  ): { blob: Blob; file: File; duration: number } {
    const audioChunks = response?.audioChunks ?? []
    if (audioChunks.length === 0) {
      throw new Error('MOSS TTS did not return any audio.')
    }

    const mergedAudio = mergeChunkChannels(audioChunks)
    if (mergedAudio.channels.length === 0 || mergedAudio.sampleRate <= 0) {
      throw new Error('MOSS TTS returned invalid audio data.')
    }

    const spedUpChannels = applyPlaybackSpeed(mergedAudio.channels, speed)
    const blob = createFloat32WavBlob(spedUpChannels, mergedAudio.sampleRate)
    const file = new File([blob], createOutputFileName(text, voice), {
      type: 'audio/wav',
      lastModified: Date.now(),
    })

    return {
      blob,
      file,
      duration: getAudioDurationSeconds(spedUpChannels, mergedAudio.sampleRate),
    }
  }

  private async synthesizeSpeech({
    text,
    voice,
    speed,
    onProgress,
    signal,
  }: {
    text: string
    voice: MossTtsVoice
    speed: number
    onProgress?: (stage: string, fraction?: number) => void
    signal?: AbortSignal
  }): Promise<{ blob: Blob; file: File; duration: number }> {
    this.throwIfAborted(signal)
    onProgress?.('Generating multilingual speech in worker...')
    const response = await this.requestWorker(
      'synthesize',
      { text, voiceName: voice },
      onProgress,
      signal,
    )
    this.throwIfAborted(signal)
    return this.createSpeechResult(response, text, voice, speed)
  }

  async generateSpeechFile({
    text,
    voice,
    speed,
    onProgress,
    signal,
  }: GenerateSpeechOptions): Promise<{ blob: Blob; file: File; duration: number }> {
    const trimmedText = validateTtsGenerateRequest({
      text,
      isSupported: this.isSupported(),
      unsupportedMessage: 'This browser cannot run the local MOSS multilingual TTS runtime.',
    })
    this.throwIfAborted(signal)

    return this.withGenerationLock(async () => {
      const epoch = this.epoch
      await this.prepareForSpeech(epoch, onProgress, signal)
      if (epoch !== this.epoch) throw new Error(LOCAL_INFERENCE_UNLOADED_MESSAGE)
      this.incrementJobs()

      try {
        return await this.synthesizeSpeech({
          text: trimmedText,
          voice,
          speed,
          onProgress,
          signal,
        })
      } catch (error) {
        if (signal?.aborted) {
          throw this.abortError()
        }
        const message = error instanceof Error ? error.message : String(error)
        if (epoch !== this.epoch) throw error
        logger.error('Failed to generate speech with MOSS TTS runtime', error)
        this.upsertRuntime('error', message)
        throw error
      } finally {
        if (epoch === this.epoch) this.decrementJobs()
      }
    })
  }
}

export const mossTtsService = new MossTtsService()
