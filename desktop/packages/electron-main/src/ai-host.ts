/**
 * Main-process supervisor and disk cache manager for local AI inference (M11).
 *
 * Spawns `ai-worker.cjs` (`utilityProcess`) lazily on first transcription request, decodes audio in
 * the Rust engine to 16 kHz mono PCM (`decodeAudioMono16k`), persists model caches under
 * `<userData>/models/`, and shuts down the worker after 5 minutes of idle time.
 */
import { type BrowserWindow, type IpcMain, utilityProcess, type UtilityProcess } from 'electron'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import type {
  AiModelCacheEntry,
  AiTranscriptionOptions,
  AiTranscriptionProgress,
  AiTranscriptionResult,
} from '@editor/host-bridge'
import {
  AI_MODELS_DELETE_CHANNEL,
  AI_MODELS_DIR_CHANNEL,
  AI_MODELS_LIST_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
} from './channels'
import type { EngineHost } from './engine-host'

const IDLE_SHUTDOWN_MS = 5 * 60 * 1000

const KNOWN_DISK_MODELS: ReadonlyArray<{
  readonly id: string
  readonly label: string
  readonly relPaths: readonly string[]
}> = [
  {
    id: 'whisper-tiny',
    label: 'Whisper Tiny (Native ONNX)',
    relPaths: ['onnx-community/whisper-tiny'],
  },
  {
    id: 'whisper-base',
    label: 'Whisper Base (Native ONNX)',
    relPaths: ['onnx-community/whisper-base'],
  },
  {
    id: 'whisper-small',
    label: 'Whisper Small (Native ONNX)',
    relPaths: ['onnx-community/whisper-small'],
  },
  {
    id: 'whisper-large',
    label: 'Whisper Large v3 Turbo (Native ONNX)',
    relPaths: ['onnx-community/whisper-large-v3-turbo'],
  },
]

async function dirSizeBytes(targetDir: string): Promise<number> {
  let total = 0
  try {
    const entries = await fs.readdir(targetDir, { withFileTypes: true })
    for (const entry of entries) {
      const full = path.join(targetDir, entry.name)
      if (entry.isDirectory()) {
        total += await dirSizeBytes(full)
      } else if (entry.isFile()) {
        const st = await fs.stat(full)
        total += st.size
      }
    }
  } catch {
    return 0
  }
  return total
}

export class AiHost {
  readonly modelsDir: string
  private readonly workerScript: string
  private readonly getHost: () => EngineHost | null
  private readonly onProgress: (jobId: string, progress: AiTranscriptionProgress) => void
  private child: UtilityProcess | null = null
  private readyPromise: Promise<UtilityProcess> | null = null
  private idleTimer: ReturnType<typeof setTimeout> | null = null
  private nextId = 1
  private readonly pending = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >()
  private readonly activeJobs = new Set<string>()
  private shuttingDown = false

  constructor(options: {
    readonly workerScript: string
    readonly userDataDir: string
    readonly getHost: () => EngineHost | null
    readonly onProgress: (jobId: string, progress: AiTranscriptionProgress) => void
  }) {
    this.workerScript = options.workerScript
    this.modelsDir = path.join(options.userDataDir, 'models')
    this.getHost = options.getHost
    this.onProgress = options.onProgress
  }

  private clearIdleTimer(): void {
    if (this.idleTimer) {
      clearTimeout(this.idleTimer)
      this.idleTimer = null
    }
  }

  private scheduleIdleShutdown(): void {
    this.clearIdleTimer()
    if (this.activeJobs.size > 0 || !this.child || this.shuttingDown) return
    this.idleTimer = setTimeout(() => {
      this.idleTimer = null
      if (this.activeJobs.size === 0) {
        void this.shutdownWorker()
      }
    }, IDLE_SHUTDOWN_MS)
  }

  private async ensureWorker(): Promise<UtilityProcess> {
    if (this.shuttingDown) {
      throw new Error('AI worker is shutting down')
    }
    this.clearIdleTimer()
    if (this.child && this.readyPromise) {
      return this.readyPromise
    }

    await fs.mkdir(this.modelsDir, { recursive: true })
    const child = utilityProcess.fork(this.workerScript, [], {
      serviceName: 'DroneClean AI Worker',
    })
    this.child = child

    this.readyPromise = new Promise<UtilityProcess>((resolve, reject) => {
      const cleanup = (errorMsg: string) => {
        for (const [, p] of this.pending) {
          p.reject(new Error(errorMsg))
        }
        this.pending.clear()
        if (this.child === child) {
          this.child = null
          this.readyPromise = null
        }
        this.clearIdleTimer()
        reject(new Error(errorMsg))
      }

      child.on('message', (data: Record<string, unknown>) => {
        if (data.type === 'ready') {
          resolve(child)
          return
        }
        if (data.type === 'progress' && typeof data.jobId === 'string' && data.progress) {
          this.onProgress(data.jobId, data.progress as AiTranscriptionProgress)
          return
        }
        if (typeof data.id === 'number') {
          const entry = this.pending.get(data.id)
          if (!entry) return
          this.pending.delete(data.id)
          if (data.ok) {
            entry.resolve(data.result)
          } else {
            entry.reject(new Error(String(data.error ?? 'AI worker request failed')))
          }
        }
      })

      child.on('exit', (code) => {
        cleanup(`AI worker exited (code ${code})`)
      })
    })

    return this.readyPromise
  }

  async transcribe(
    jobId: string,
    absPath: string,
    options?: AiTranscriptionOptions,
  ): Promise<AiTranscriptionResult> {
    const host = this.getHost()
    if (!host) {
      throw new Error('Native engine host is not running')
    }

    this.activeJobs.add(jobId)
    this.clearIdleTimer()
    try {
      this.onProgress(jobId, { stage: 'decoding', progress: 0.05 })
      const resolvedPath = path.resolve(absPath)
      const samples = await host.decodeAudioMono16k(resolvedPath)

      const worker = await this.ensureWorker()
      const id = this.nextId++

      const result = await new Promise<AiTranscriptionResult>((resolve, reject) => {
        this.pending.set(id, {
          resolve: (value) => resolve(value as AiTranscriptionResult),
          reject,
        })
        worker.postMessage({
          type: 'transcribe',
          id,
          jobId,
          samples,
          modelsDir: this.modelsDir,
          model: options?.model,
          language: options?.language,
          quantization: options?.quantization,
        })
      })
      return result
    } finally {
      this.activeJobs.delete(jobId)
      this.scheduleIdleShutdown()
    }
  }

  async cancelTranscription(jobId: string): Promise<void> {
    this.child?.postMessage({ type: 'cancel', jobId })
  }

  async listDiskModels(): Promise<readonly AiModelCacheEntry[]> {
    await fs.mkdir(this.modelsDir, { recursive: true })
    const out: AiModelCacheEntry[] = []
    const coveredPaths = new Set<string>()

    for (const def of KNOWN_DISK_MODELS) {
      let totalBytes = 0
      const primaryDir = path.join(this.modelsDir, def.relPaths[0] ?? def.id)
      for (const rel of def.relPaths) {
        const dir = path.join(this.modelsDir, rel)
        coveredPaths.add(dir)
        totalBytes += await dirSizeBytes(dir)
      }
      out.push({
        id: def.id,
        label: def.label,
        downloaded: totalBytes > 0,
        totalBytes,
        path: primaryDir,
      })
    }

    // Include any other cached folders directly placed inside `<userData>/models/`.
    try {
      const topEntries = await fs.readdir(this.modelsDir, { withFileTypes: true })
      for (const entry of topEntries) {
        if (!entry.isDirectory()) continue
        const full = path.join(this.modelsDir, entry.name)
        if (entry.name === 'onnx-community') continue
        if (coveredPaths.has(full)) continue
        const totalBytes = await dirSizeBytes(full)
        out.push({
          id: entry.name,
          label: entry.name,
          downloaded: totalBytes > 0,
          totalBytes,
          path: full,
        })
      }
    } catch {
      // Directory empty or unreadable.
    }

    return out
  }

  async deleteDiskModel(id: string): Promise<boolean> {
    const known = KNOWN_DISK_MODELS.find((m) => m.id === id)
    const targets = known
      ? known.relPaths.map((rel) => path.join(this.modelsDir, rel))
      : [path.resolve(this.modelsDir, path.basename(id))]

    let deleted = false
    for (const target of targets) {
      const rel = path.relative(this.modelsDir, target)
      if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) continue
      try {
        await fs.stat(target)
        await fs.rm(target, { recursive: true, force: true })
        deleted = true
      } catch {
        // Not present.
      }
    }
    return deleted
  }

  private async shutdownWorker(): Promise<void> {
    this.clearIdleTimer()
    const child = this.child
    if (!child) return
    this.child = null
    this.readyPromise = null
    try {
      child.postMessage({ type: 'shutdown' })
    } catch {}
    try {
      child.kill()
    } catch {}
  }

  async shutdown(): Promise<void> {
    this.shuttingDown = true
    await this.shutdownWorker()
  }
}

export function registerAiIpc(options: {
  readonly ipcMain: IpcMain
  readonly workerScript: string
  readonly userDataDir: string
  readonly getHost: () => EngineHost | null
  readonly getWindow: () => BrowserWindow | null
}): AiHost {
  const aiHost = new AiHost({
    workerScript: options.workerScript,
    userDataDir: options.userDataDir,
    getHost: options.getHost,
    onProgress: (jobId, progress) => {
      const win = options.getWindow()
      if (win && !win.isDestroyed()) {
        win.webContents.send(AI_TRANSCRIBE_PROGRESS_CHANNEL, { jobId, progress })
      }
    },
  })

  options.ipcMain.handle(
    AI_TRANSCRIBE_CHANNEL,
    async (_e, jobId: string, absPath: string, aiOptions?: AiTranscriptionOptions) =>
      aiHost.transcribe(jobId, absPath, aiOptions),
  )

  options.ipcMain.handle(AI_TRANSCRIBE_CANCEL_CHANNEL, async (_e, jobId: string) =>
    aiHost.cancelTranscription(jobId),
  )

  options.ipcMain.handle(AI_MODELS_DIR_CHANNEL, async () => aiHost.modelsDir)
  options.ipcMain.handle(AI_MODELS_LIST_CHANNEL, async () => aiHost.listDiskModels())
  options.ipcMain.handle(AI_MODELS_DELETE_CHANNEL, async (_e, id: string) =>
    aiHost.deleteDiskModel(id),
  )

  return aiHost
}
