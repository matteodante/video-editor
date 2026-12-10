import type { BrowserWindow, Dialog, IpcMain, IpcMainInvokeEvent } from 'electron'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import type {
  MemoryReservation,
  ModelDownloadProgress,
  NativeTranscript,
  SourceSpan,
  SubtitleCue,
  SubtitleFileFormat,
  TranscribeProgress,
  TranscribeRequest,
  TranscriptionModel,
} from '@editor/host-bridge'
import {
  AI_CANCEL_MODEL_DOWNLOAD_CHANNEL,
  AI_DOWNLOAD_MODEL_CHANNEL,
  AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL,
  AI_MODELS_CHANNEL,
  AI_PAUSES_CHANNEL,
  AI_REMOVE_MODEL_CHANNEL,
  AI_RESERVATION_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
  CAPTIONS_FOR_TIMELINE_CHANNEL,
  CAPTIONS_OPEN_FILE_CHANNEL,
  CAPTIONS_SAVE_FILE_CHANNEL,
  CAPTIONS_WRITE_BESIDE_CHANNEL,
  type KeyedProgressEvent,
} from './channels'
import type { EngineHost } from './engine-host'
import { writeFileAtomic } from './workspace-fs'
import { pickOpenPath, pickSavePath } from './workspace-ipc'

/** The rejection of `downloadModel` after `cancelModelDownload`. */
export const DOWNLOAD_CANCELLED = 'model download cancelled'

const MAX_REDIRECTS = 10
const DOWNLOAD_PROGRESS_INTERVAL_MS = 100
const TRANSCRIBE_POLL_MS = 250

const ONNXRUNTIME_LIBRARY: Partial<Record<NodeJS.Platform, { readonly dir: string; readonly lib: string }>> = {
  darwin: { dir: 'macos-arm64', lib: 'libonnxruntime.dylib' },
  win32: { dir: 'windows-x64', lib: 'onnxruntime.dll' },
}

/**
 * The ONNX Runtime library transcription loads: `EDITOR_ONNXRUNTIME_PATH`, the packaged `<resources>/onnxruntime/<lib>`,
 * or in development the nearest `vendor/onnxruntime/<platform>/<lib>` above the shell, where
 * `scripts/fetch-onnxruntime.sh` writes it beside `vendor/ffmpeg`. The engine fails with "inference runtime missing"
 * when the returned path does not exist.
 */
export function resolveOnnxRuntimePath(options: {
  readonly isPackaged: boolean
  readonly resourcesPath: string
  readonly shellDir: string
  readonly env?: NodeJS.ProcessEnv
  readonly platform?: NodeJS.Platform
  readonly existsSync?: (p: string) => boolean
}): string {
  const override = (options.env ?? process.env).EDITOR_ONNXRUNTIME_PATH?.trim()
  if (override) return path.resolve(override)
  const platform = options.platform ?? process.platform
  const target = ONNXRUNTIME_LIBRARY[platform] ?? { dir: platform, lib: 'libonnxruntime.so' }
  if (options.isPackaged) return path.join(options.resourcesPath, 'onnxruntime', target.lib)
  const exists = options.existsSync ?? existsSync
  const vendored = (root: string) => path.join(root, 'vendor', 'onnxruntime', target.dir, target.lib)
  const shellDir = path.resolve(options.shellDir)
  for (let dir = shellDir; ; dir = path.dirname(dir)) {
    if (exists(vendored(dir)) || exists(path.join(dir, 'vendor', 'ffmpeg'))) return vendored(dir)
    if (path.dirname(dir) === dir) return vendored(shellDir)
  }
}

/** GETs `url`, following redirects by hand so that every hop is https. */
async function fetchHttps(url: string, signal: AbortSignal, doFetch: typeof fetch): Promise<Response> {
  let current = new URL(url)
  for (let hop = 0; hop <= MAX_REDIRECTS; hop++) {
    if (current.protocol !== 'https:') {
      throw new Error(`refusing a model download that is not https: ${current.origin}`)
    }
    const res = await doFetch(current, { redirect: 'manual', signal })
    const location = res.status >= 300 && res.status < 400 ? res.headers.get('location') : null
    if (!location) return res
    await res.body?.cancel()
    current = new URL(location, current)
  }
  throw new Error(`too many redirects downloading ${url}`)
}

/** Streams `url` into `partPath`. Any failure, and an abort of `signal`, deletes `partPath`. */
export async function downloadToPart(options: {
  readonly url: string
  readonly partPath: string
  readonly signal: AbortSignal
  readonly fetch?: typeof fetch
  readonly onBytes?: (receivedBytes: number) => void
}): Promise<void> {
  const { partPath, signal } = options
  try {
    const res = await fetchHttps(options.url, signal, options.fetch ?? fetch)
    if (!res.ok || !res.body) throw new Error(`download failed with HTTP ${res.status}: ${options.url}`)
    await fs.mkdir(path.dirname(partPath), { recursive: true })
    const file = await fs.open(partPath, 'w')
    try {
      const reader = res.body.getReader()
      let received = 0
      for (;;) {
        const { done, value } = await reader.read()
        if (done) break
        await file.write(value)
        received += value.byteLength
        options.onBytes?.(received)
      }
    } finally {
      await file.close()
    }
  } catch (err) {
    await fs.rm(partPath, { force: true })
    throw signal.aborted ? new Error(DOWNLOAD_CANCELLED) : err
  }
}

/**
 * Downloads each of the model's files that is not installed into its `.part` file and has the engine verify (size and
 * SHA-256) and install it. A mismatch rejects with the engine's "checksum mismatch" and the file is not installed.
 */
export async function downloadModel(options: {
  readonly host: Pick<EngineHost, 'visionModels' | 'visionInstallPart'>
  readonly modelsRoot: string
  readonly modelId: string
  readonly signal: AbortSignal
  readonly fetch?: typeof fetch
  readonly onProgress: (progress: ModelDownloadProgress) => void
}): Promise<void> {
  const { host, modelsRoot, modelId, signal } = options
  const model = (await host.visionModels(modelsRoot)).find((m) => m.id === modelId)
  if (!model) throw new Error(`unknown model \`${modelId}\``)
  const pending = model.files.filter((f) => model.missing.includes(f.name))
  const totalBytes = pending.reduce((sum, f) => sum + f.bytes, 0)
  let installedBytes = 0
  let reportedAt = 0
  const report = (receivedBytes: number, always: boolean) => {
    const now = Date.now()
    if (!always && now - reportedAt < DOWNLOAD_PROGRESS_INTERVAL_MS) return
    reportedAt = now
    options.onProgress({ modelId, receivedBytes, totalBytes })
  }
  report(0, true)
  for (const file of pending) {
    if (signal.aborted) throw new Error(DOWNLOAD_CANCELLED)
    await downloadToPart({
      url: file.url,
      partPath: path.join(model.path, `${file.name}.part`),
      signal,
      fetch: options.fetch,
      onBytes: (received) => report(installedBytes + received, false),
    })
    await host.visionInstallPart(modelsRoot, modelId, file.name)
    installedBytes += file.bytes
    report(installedBytes, true)
  }
}

/**
 * Deletes the Whisper files the Node transcription worker of earlier versions cached under
 * `<modelsRoot>/onnx-community/` (nothing reads them since the engine transcribes), then that
 * folder if it is left empty. Returns the names of the folders removed.
 */
export async function removeEarlierWhisperCache(modelsRoot: string): Promise<string[]> {
  const cacheRoot = path.join(modelsRoot, 'onnx-community')
  const entries = await fs.readdir(cacheRoot, { withFileTypes: true }).catch(() => [])
  const removed: string[] = []
  for (const entry of entries) {
    if (!entry.isDirectory() || !entry.name.startsWith('whisper-')) continue
    await fs.rm(path.join(cacheRoot, entry.name), { recursive: true, force: true })
    removed.push(entry.name)
  }
  if (removed.length > 0) await fs.rmdir(cacheRoot).catch(() => {})
  return removed
}

function requireHost(getHost: () => EngineHost | null): EngineHost {
  const host = getHost()
  if (!host) throw new Error('EngineHost is not initialized')
  return host
}

function sendProgress<T>(event: IpcMainInvokeEvent, channel: string, key: string, progress: T): void {
  if (!event.sender.isDestroyed()) event.sender.send(channel, { key, progress } satisfies KeyedProgressEvent<T>)
}

/** `AiBridge` over the engine's transcription. `downloadModel` is the only network access. */
export function registerAiIpc(options: {
  readonly ipcMain: IpcMain
  readonly getHost: () => EngineHost | null
  readonly modelsRoot: string
  readonly runtimePath: string
  readonly fetch?: typeof fetch
}): void {
  const { ipcMain, getHost, modelsRoot, runtimePath } = options
  const downloads = new Map<string, AbortController>()

  ipcMain.handle(AI_MODELS_CHANNEL, async (): Promise<TranscriptionModel[]> =>
    (await requireHost(getHost).visionModels(modelsRoot)).map((m) => ({
      id: m.id,
      label: m.label,
      licence: m.licence,
      installed: m.installed,
      downloadBytes: m.downloadBytes,
      installedBytes: m.installedBytes,
    })),
  )
  ipcMain.handle(AI_DOWNLOAD_MODEL_CHANNEL, async (event, modelId: string): Promise<void> => {
    if (downloads.has(modelId)) throw new Error(`model \`${modelId}\` is already downloading`)
    const controller = new AbortController()
    downloads.set(modelId, controller)
    try {
      await downloadModel({
        host: requireHost(getHost),
        modelsRoot,
        modelId,
        signal: controller.signal,
        fetch: options.fetch,
        onProgress: (progress) => sendProgress(event, AI_MODEL_DOWNLOAD_PROGRESS_CHANNEL, modelId, progress),
      })
    } finally {
      downloads.delete(modelId)
    }
  })
  ipcMain.handle(AI_CANCEL_MODEL_DOWNLOAD_CHANNEL, (_e, modelId: string): void => {
    downloads.get(modelId)?.abort()
  })
  ipcMain.handle(AI_REMOVE_MODEL_CHANNEL, (_e, modelId: string): Promise<boolean> =>
    requireHost(getHost).visionRemoveModel(modelsRoot, modelId),
  )
  ipcMain.handle(AI_RESERVATION_CHANNEL, (_e, modelId: string, seconds: number): Promise<MemoryReservation> =>
    requireHost(getHost).transcribeReservation(modelId, seconds),
  )
  ipcMain.handle(AI_TRANSCRIBE_CHANNEL, async (event, request: TranscribeRequest): Promise<NativeTranscript> => {
    const host = requireHost(getHost)
    const { jobId } = request
    let polling = false
    const timer = setInterval(() => {
      if (polling) return
      polling = true
      host
        .transcribeProgress(jobId)
        .then((progress) => {
          if (progress) sendProgress(event, AI_TRANSCRIBE_PROGRESS_CHANNEL, jobId, progress as TranscribeProgress)
        })
        .catch(() => {})
        .finally(() => {
          polling = false
        })
    }, TRANSCRIBE_POLL_MS)
    try {
      const transcript = await host.transcribeMedia({
        jobId,
        path: path.resolve(request.absPath),
        modelsRoot,
        runtimePath,
        modelId: request.modelId,
        language: request.language,
        allowOverBudget: request.allowOverBudget,
      })
      return JSON.parse(transcript) as NativeTranscript
    } finally {
      clearInterval(timer)
    }
  })
  ipcMain.handle(AI_TRANSCRIBE_CANCEL_CHANNEL, async (_e, jobId: string): Promise<void> => {
    await requireHost(getHost).transcribeCancel(jobId)
  })
  ipcMain.handle(
    AI_PAUSES_CHANNEL,
    (_e, transcript: NativeTranscript, minGapSeconds: number, window?: SourceSpan): Promise<SourceSpan[]> =>
      requireHost(getHost).transcriptPauses(JSON.stringify(transcript), minGapSeconds, window),
  )
}

const SUBTITLE_FORMATS: readonly SubtitleFileFormat[] = ['srt', 'vtt', 'ass']

function subtitleFormat(value: string): SubtitleFileFormat {
  const format = SUBTITLE_FORMATS.find((f) => f === value.replace(/^\./, '').toLowerCase())
  if (!format) throw new Error(`unsupported subtitle format \`${value}\` (srt, vtt, ass)`)
  return format
}

/** `CaptionsBridge`: SRT, WebVTT and ASS files, parsed and written by the engine. */
export function registerCaptionsIpc(options: {
  readonly ipcMain: IpcMain
  readonly dialog: Dialog
  readonly getHost: () => EngineHost | null
  readonly getWindow: () => BrowserWindow | null
}): void {
  const { ipcMain, dialog, getHost, getWindow } = options

  ipcMain.handle(CAPTIONS_OPEN_FILE_CHANNEL, async () => {
    const filePath = await pickOpenPath(dialog, getWindow(), [{ name: 'Subtitles', extensions: SUBTITLE_FORMATS }])
    if (!filePath) return null
    const format = subtitleFormat(path.extname(filePath))
    const cues: readonly SubtitleCue[] = await requireHost(getHost).subtitlesParse(
      await fs.readFile(filePath, 'utf8'),
      format,
    )
    return { path: filePath, format, cues }
  })
  ipcMain.handle(
    CAPTIONS_FOR_TIMELINE_CHANNEL,
    (_e, transcripts: readonly { readonly mediaId: string; readonly transcript: NativeTranscript }[]) =>
      requireHost(getHost).captionsForProject(
        transcripts.map((t) => ({ mediaId: t.mediaId, transcriptJson: JSON.stringify(t.transcript) })),
      ),
  )
  ipcMain.handle(
    CAPTIONS_SAVE_FILE_CHANNEL,
    async (_e, cues: readonly SubtitleCue[], formatValue: string, defaultName?: string): Promise<string | null> => {
      const format = subtitleFormat(formatValue)
      const filePath = await pickSavePath(dialog, getWindow(), {
        defaultPath: defaultName ?? `captions.${format}`,
        filters: [{ name: format.toUpperCase(), extensions: [format] }],
      })
      if (!filePath) return null
      await writeFileAtomic(filePath, await requireHost(getHost).subtitlesWrite(cues, format))
      return filePath
    },
  )
  ipcMain.handle(
    CAPTIONS_WRITE_BESIDE_CHANNEL,
    async (_e, cues: readonly SubtitleCue[], videoPath: string): Promise<string> => {
      if (typeof videoPath !== 'string' || !path.isAbsolute(videoPath)) {
        throw new Error('the video path of a subtitle file must be absolute')
      }
      return writeNewFileBeside(videoPath, '.srt', await requireHost(getHost).subtitlesWrite(cues, 'srt'))
    },
  )
}

/** Creates `<video name><extension>` beside `videoPath`, or `<video name> (n)<extension>` when that exists. */
async function writeNewFileBeside(videoPath: string, extension: string, text: string): Promise<string> {
  const parsed = path.parse(videoPath)
  const base = path.join(parsed.dir, parsed.name)
  for (let n = 1; n < 1000; n++) {
    const candidate = n === 1 ? `${base}${extension}` : `${base} (${n})${extension}`
    try {
      await fs.writeFile(candidate, text, { encoding: 'utf8', flag: 'wx' })
      return candidate
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error
    }
  }
  throw new Error(`no free subtitle file name beside ${videoPath}`)
}
