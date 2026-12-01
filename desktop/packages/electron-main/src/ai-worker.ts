/**
 * Isolated Node/ONNX AI inference worker (Electron `utilityProcess`, M11).
 *
 * Spawned lazily on demand by `AiHost` (`ai-host.ts`), loads `@huggingface/transformers` with
 * `onnxruntime-node` and disk-backed caches in `<userData>/models/`, and shuts down automatically
 * after 5 minutes of idle time so steady-state editor memory stays low.
 */
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'

interface AiTranscribeMsg {
  type: 'transcribe'
  id: number
  jobId: string
  samples: Float32Array | number[]
  modelsDir: string
  model?: string
  language?: string
  quantization?: string
}

interface AiCancelMsg {
  type: 'cancel'
  jobId: string
}

interface AiShutdownMsg {
  type: 'shutdown'
  id?: number
}

type AiWorkerMessage = AiTranscribeMsg | AiCancelMsg | AiShutdownMsg

interface TransformersChunk {
  text?: string
  timestamp?: [number, number | null]
}

interface TransformersAsrOutput {
  text?: string
  chunks?: TransformersChunk[]
}

type AsrCallable = (
  audio: Float32Array,
  options?: Record<string, unknown>,
) => Promise<TransformersAsrOutput | TransformersAsrOutput[]>

interface TransformersModule {
  env: {
    cacheDir?: string
    localModelPath?: string
    allowRemoteModels?: boolean
    useBrowserCache?: boolean
  }
  pipeline: (
    task: 'automatic-speech-recognition',
    model: string,
    options?: Record<string, unknown>,
  ) => Promise<AsrCallable>
}

const WHISPER_MODEL_MAP: Record<string, string> = {
  'whisper-tiny': 'onnx-community/whisper-tiny',
  'whisper-base': 'onnx-community/whisper-base',
  'whisper-small': 'onnx-community/whisper-small',
  'whisper-large': 'onnx-community/whisper-large-v3-turbo',
}

const port = (process as unknown as { parentPort?: Electron.ParentPort }).parentPort
if (!port) {
  throw new Error('ai-worker must run inside an Electron utilityProcess')
}

const cancelledJobs = new Set<string>()
let cachedModule: TransformersModule | null = null
let cachedKey = ''
let cachedAsr: AsrCallable | null = null

function loadTransformers(): TransformersModule {
  if (cachedModule) return cachedModule
  const candidates = [
    __filename,
    path.join(process.cwd(), 'package.json'),
    path.resolve(__dirname, '../package.json'),
    path.resolve(__dirname, '../../package.json'),
    path.resolve(__dirname, '../../../desktop/package.json'),
    path.resolve(__dirname, '../../../../desktop/package.json'),
  ]
  for (const anchor of candidates) {
    if (!existsSync(anchor)) continue
    try {
      const req = createRequire(anchor)
      const resolved = req.resolve('@huggingface/transformers')
      const mod = req(resolved) as TransformersModule
      cachedModule = mod
      return mod
    } catch {
      // Try next candidate root.
    }
  }
  throw new Error('Native AI runtime (@huggingface/transformers + onnxruntime-node) is not installed')
}

function resolveWhisperDtype(quantization?: string): string | Record<string, string> {
  if (quantization === 'hybrid') {
    return { encoder_model: 'fp32', decoder_model_merged: 'q4' }
  }
  if (quantization && quantization.trim().length > 0) {
    return quantization.trim()
  }
  return { encoder_model: 'fp32', decoder_model_merged: 'q4' }
}

function resolveModelRepo(model?: string): string {
  const key = (model ?? 'whisper-base').trim()
  const mapped = WHISPER_MODEL_MAP[key]
  if (mapped) return mapped
  if (key.startsWith('onnx-community/')) return key
  throw new Error(`Model "${key}" is handled by the WebGPU worker rather than Node ONNX`)
}

port.on('message', async (event) => {
  const msg = event.data as AiWorkerMessage
  const id = 'id' in msg && typeof msg.id === 'number' ? msg.id : undefined
  const reply = (payload: Record<string, unknown>) => port.postMessage({ ...payload, id })

  try {
    switch (msg.type) {
      case 'cancel':
        cancelledJobs.add(String(msg.jobId ?? ''))
        return

      case 'shutdown':
        cachedAsr = null
        cachedKey = ''
        if (id !== undefined) reply({ ok: true })
        process.exit(0)
        return

      case 'transcribe': {
        const jobId = String(msg.jobId ?? '')
        cancelledJobs.delete(jobId)
        const hfModel = resolveModelRepo(msg.model)
        const dtype = resolveWhisperDtype(msg.quantization)
        const transformers = loadTransformers()
        transformers.env.cacheDir = msg.modelsDir
        transformers.env.localModelPath = msg.modelsDir
        transformers.env.allowRemoteModels = true
        transformers.env.useBrowserCache = false

        port.postMessage({
          type: 'progress',
          jobId,
          progress: { stage: 'loading', progress: 0.1, message: `Loading ${hfModel}` },
        })

        const pipelineKey = `${hfModel}|${JSON.stringify(dtype)}|${msg.modelsDir}`
        if (!cachedAsr || cachedKey !== pipelineKey) {
          cachedAsr = await transformers.pipeline('automatic-speech-recognition', hfModel, {
            dtype,
            cache_dir: msg.modelsDir,
          })
          cachedKey = pipelineKey
        }

        if (cancelledJobs.delete(jobId)) {
          throw new Error('Transcription cancelled')
        }

        const samples =
          msg.samples instanceof Float32Array ? msg.samples : new Float32Array(msg.samples ?? [])

        port.postMessage({
          type: 'progress',
          jobId,
          progress: { stage: 'transcribing', progress: 0.35, message: 'Transcribing locally' },
        })

        const raw = await cachedAsr(samples, {
          return_timestamps: 'word',
          chunk_length_s: 30,
          stride_length_s: 5,
          ...(msg.language && msg.language !== 'auto' ? { language: msg.language } : {}),
        })

        if (cancelledJobs.delete(jobId)) {
          throw new Error('Transcription cancelled')
        }

        const output = Array.isArray(raw) ? (raw[0] ?? {}) : (raw ?? {})
        const chunks = (output.chunks ?? [])
          .filter((c) => typeof c.text === 'string' && c.text.trim().length > 0)
          .map((c) => {
            const start = typeof c.timestamp?.[0] === 'number' ? c.timestamp[0] : 0
            const end = typeof c.timestamp?.[1] === 'number' ? c.timestamp[1] : null
            return {
              text: String(c.text ?? ''),
              timestamp: [start, end] as const,
            }
          })

        port.postMessage({
          type: 'progress',
          jobId,
          progress: { stage: 'transcribing', progress: 1 },
        })

        reply({
          ok: true,
          result: {
            text: String(output.text ?? ''),
            chunks,
          },
        })
        return
      }
    }
  } catch (error) {
    reply({
      ok: false,
      error: error instanceof Error ? error.message : String(error),
    })
  }
})

port.postMessage({ type: 'ready', pid: process.pid })
