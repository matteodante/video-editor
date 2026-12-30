import type { BrowserWindow, Dialog, IpcMain, IpcMainInvokeEvent } from 'electron'
import { constants as fsConstants, existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import { setTimeout as delay } from 'node:timers/promises'
import path from 'node:path'
import type {
  MemoryReservation,
  ModelDownloadProgress,
  NativeTranscript,
  SongBeats,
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
  AI_SCENE_CUTS_CHANNEL,
  AI_SONG_BEATS_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
  CAPTIONS_FOR_TIMELINE_CHANNEL,
  CAPTIONS_OPEN_FILE_CHANNEL,
  CAPTIONS_SAVE_FILE_CHANNEL,
  CAPTIONS_WRITE_BESIDE_CHANNEL,
  type KeyedProgressEvent,
} from './channels'
import { resolveLocalModelPack, type LocalPackOptions } from './local-model-packs'
import type { EngineHost } from './engine-host'
import { authorize, type OperationPolicy } from './operation-policy'
import { writeFileAtomic } from './workspace-fs'
import { pickOpenPath, pickSavePath } from './workspace-ipc'

/** The rejection of `downloadModel` after `cancelModelDownload`. */
export const DOWNLOAD_CANCELLED = 'model download cancelled'

/** Base domains allowed for model downloads and HTTPS redirects (exact host or subdomain). */
export const DEFAULT_ALLOWED_MODEL_HOSTS: readonly string[] = ['huggingface.co', 'hf.co']
/** Hard upper bound when a caller omits an explicit per-file byte cap (1 GiB). */
export const DEFAULT_MAX_DOWNLOAD_BYTES = 1024 * 1024 * 1024

const MAX_REDIRECTS = 10
const DOWNLOAD_PROGRESS_INTERVAL_MS = 100
const TRANSCRIBE_POLL_MS = 250

const ONNXRUNTIME_LIBRARY: Partial<Record<NodeJS.Platform, { readonly dir: string; readonly lib: string }>> = {
  darwin: { dir: 'macos-arm64', lib: 'libonnxruntime.dylib' },
  win32: { dir: 'windows-x64', lib: 'onnxruntime.dll' },
}

interface ShellPlaces {
  readonly isPackaged: boolean
  readonly resourcesPath: string
  readonly shellDir: string
  readonly env?: NodeJS.ProcessEnv
  readonly platform?: NodeJS.Platform
  readonly existsSync?: (p: string) => boolean
}

/** `file` in the nearest `vendor/` above the shell that has it, or beside `vendor/ffmpeg`, where the scripts fetch it. */
function vendoredPath(options: ShellPlaces, ...file: readonly string[]): string {
  const exists = options.existsSync ?? existsSync
  const vendored = (root: string) => path.join(root, 'vendor', ...file)
  const shellDir = path.resolve(options.shellDir)
  for (let dir = shellDir; ; dir = path.dirname(dir)) {
    if (exists(vendored(dir)) || exists(path.join(dir, 'vendor', 'ffmpeg'))) return vendored(dir)
    if (path.dirname(dir) === dir) return vendored(shellDir)
  }
}

/**
 * The ONNX Runtime library the engine loads: `EDITOR_ONNXRUNTIME_PATH`, the packaged `<resources>/onnxruntime/<lib>`,
 * or in development the one `scripts/fetch-onnxruntime.sh` writes. The engine fails with "inference runtime missing"
 * when the returned path does not exist.
 */
function resolveOnnxRuntimePath(options: ShellPlaces): string {
  const override = (options.env ?? process.env).EDITOR_ONNXRUNTIME_PATH?.trim()
  if (override) return path.resolve(override)
  const platform = options.platform ?? process.platform
  const target = ONNXRUNTIME_LIBRARY[platform] ?? { dir: platform, lib: 'libonnxruntime.so' }
  if (options.isPackaged) return path.join(options.resourcesPath, 'onnxruntime', target.lib)
  return vendoredPath(options, 'onnxruntime', target.dir, target.lib)
}

/**
 * The folder of the models the app ships with: `EDITOR_MODELS_DIR`, the packaged `<resources>/models`, or in
 * development the one `scripts/fetch-beat-model.sh` writes. Models the user downloads live in `userData` instead.
 */
function resolveBundledModelsDir(options: ShellPlaces): string {
  const override = (options.env ?? process.env).EDITOR_MODELS_DIR?.trim()
  if (override) return path.resolve(override)
  return options.isPackaged ? path.join(options.resourcesPath, 'models') : vendoredPath(options, 'models')
}

/** Where the files the app ships for its local models are: what `registerAiIpc` takes. */
export function resolveShippedAi(options: ShellPlaces): { runtimePath: string; bundledModelsDir: string } {
  return { runtimePath: resolveOnnxRuntimePath(options), bundledModelsDir: resolveBundledModelsDir(options) }
}

/** True when `hostname` is an exact match or subdomain of one of `allowedHosts`. */
export function isAllowedModelHost(
  hostname: string,
  allowedHosts: readonly string[] = DEFAULT_ALLOWED_MODEL_HOSTS,
): boolean {
  const host = hostname.toLowerCase()
  if (!host || host.endsWith('.')) return false
  return allowedHosts.some((allowed) => {
    const base = allowed.toLowerCase()
    return host === base || host.endsWith(`.${base}`)
  })
}

/** GETs `url`, following redirects by hand so every hop is https on an allowed host. */
async function fetchHttps(
  url: string,
  signal: AbortSignal,
  doFetch: typeof fetch,
  allowedHosts: readonly string[],
  offset: number,
): Promise<Response> {
  let current = new URL(url)
  for (let hop = 0; hop <= MAX_REDIRECTS; hop++) {
    if (current.protocol !== 'https:') {
      throw new Error(`refusing a model download that is not https: ${current.origin}`)
    }
    if (!isAllowedModelHost(current.hostname, allowedHosts)) {
      throw new Error(`refusing a model download from disallowed host: ${current.hostname}`)
    }
    const headers: Record<string, string> = { 'Accept-Encoding': 'identity' }
    if (offset > 0) headers.Range = `bytes=${offset}-`
    const res = await doFetch(current, { redirect: 'manual', signal, headers }).catch((error) => {
      throw new TransferError(String(error), { cause: error })
    })
    const location = res.status >= 300 && res.status < 400 ? res.headers.get('location') : null
    if (!location) return res
    await res.body?.cancel()
    current = new URL(location, current)
  }
  throw new Error(`too many redirects downloading ${url}`)
}

class TransferError extends Error {}

export async function writeAll(
  file: { write(data: Uint8Array): Promise<{ bytesWritten: number }> },
  data: Uint8Array,
): Promise<void> {
  for (let offset = 0; offset < data.length;) {
    const { bytesWritten } = await file.write(data.subarray(offset))
    if (bytesWritten <= 0) throw new Error('Model download write made no progress')
    offset += bytesWritten
  }
}

/** Resume partial transfers only. The engine verifies the completed file before install. */
export async function downloadToPart(options: {
  readonly url: string
  readonly partPath: string
  readonly signal: AbortSignal
  readonly fetch?: typeof fetch
  readonly maxBytes?: number
  readonly expectedBytes?: number
  readonly allowedHosts?: readonly string[]
  readonly onBytes?: (receivedBytes: number) => void
}): Promise<void> {
  const { partPath, signal } = options
  const maxBytes = options.maxBytes ?? DEFAULT_MAX_DOWNLOAD_BYTES
  const allowedHosts = options.allowedHosts ?? DEFAULT_ALLOWED_MODEL_HOSTS
  if (!Number.isFinite(maxBytes) || maxBytes < 0) {
    throw new Error(`invalid download size limit: ${maxBytes}`)
  }
  await fs.mkdir(path.dirname(partPath), { recursive: true })
  for (let attempt = 0; ; attempt++) {
    const idle = new AbortController()
    const active = AbortSignal.any([signal, idle.signal])
    const timer = setTimeout(() => idle.abort(new Error('Model download timed out')), 45_000)
    let reader: ReadableStreamDefaultReader<Uint8Array> | undefined
    try {
      active.throwIfAborted()
      const stat = await fs.lstat(partPath).catch((err: NodeJS.ErrnoException) => {
        if (err.code !== 'ENOENT') throw err
        return undefined
      })
      if (stat && (!stat.isFile() || stat.nlink !== 1)) throw new Error('Invalid partial model file')
      const offset = stat && stat.size < maxBytes ? stat.size : 0
      const res = await fetchHttps(options.url, active, options.fetch ?? fetch, allowedHosts, offset)
      reader = res.body?.getReader()
      if (res.status === 416 && offset) {
        await fs.rm(partPath, { force: true })
        throw new TransferError('Invalid partial model range')
      }
      if (!res.ok || !reader) {
        const message = `download failed with HTTP ${res.status}: ${options.url}`
        if ([408, 429, 500, 502, 503, 504].includes(res.status)) throw new TransferError(message)
        throw new Error(message)
      }
      // A server ignoring Range returns a full 200 response. Never append that response.
      let received = 0
      let expected = options.expectedBytes
      if (res.status === 206) {
        const range = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(res.headers.get('content-range') ?? '')
        if (!range || Number(range[1]) !== offset || Number(range[2]) + 1 !== Number(range[3]) ||
            Number(range[3]) > maxBytes || (expected !== undefined && Number(range[3]) !== expected)) {
          throw new Error('Invalid model download Content-Range')
        }
        received = offset
        expected = Number(range[3])
      }
      const length = res.headers.get('content-length')
      if (length !== null) {
        const trimmedLength = length.trim()
        if (!/^\d+$/.test(trimmedLength)) throw new Error('Invalid model download Content-Length')
        const total = received + Number(trimmedLength)
        if (total > maxBytes) throw new Error(`download exceeds maximum size (${total} > ${maxBytes} bytes)`)
        expected ??= total
      }
      if (!received && stat) await fs.unlink(partPath)
      const appendFlags = fsConstants.O_WRONLY | fsConstants.O_APPEND | (fsConstants.O_NOFOLLOW ?? 0)
      const file = received ? await fs.open(partPath, appendFlags) : await fs.open(partPath, 'wx')
      try {
        if (received && (await file.stat()).size !== received) {
          throw new TransferError('Partial model file changed during resume')
        }
        for (;;) {
          active.throwIfAborted()
          timer.refresh()
          const { done, value } = await reader.read().catch((error) => {
            throw new TransferError(String(error), { cause: error })
          })
          if (done) break
          received += value.byteLength
          if (received > maxBytes) throw new Error(`download exceeds maximum size (${received} > ${maxBytes} bytes)`)
          await writeAll(file, value)
          options.onBytes?.(received)
        }
        if (expected !== undefined && received !== expected) throw new TransferError('Incomplete model download')
      } finally {
        await file.close()
      }
      active.throwIfAborted()
      return
    } catch (error) {
      if (signal.aborted || (!(error instanceof TransferError) && !idle.signal.aborted)) {
        await fs.rm(partPath, { force: true })
        throw signal.aborted ? new Error(DOWNLOAD_CANCELLED) : error
      }
      if (attempt >= 2) throw idle.signal.aborted ? idle.signal.reason : error
    } finally {
      clearTimeout(timer)
      await reader?.cancel().catch(() => {})
    }
    await delay(250 * 2 ** attempt, undefined, { signal }).catch(async () => {
      await fs.rm(partPath, { force: true }).catch(() => {})
      throw new Error(DOWNLOAD_CANCELLED)
    })
  }
}

/**
 * Downloads each of the model's files that is not installed into its `.part` file and has the engine verify (size and
 * SHA-256) and install it. A mismatch rejects with the engine's "checksum mismatch" and the file is not installed.
 */
export async function downloadModel(options: LocalPackOptions & {
  readonly host: Pick<EngineHost, 'visionModels' | 'visionInstallPart'>
  readonly modelsRoot: string
  readonly modelId: string
  readonly signal: AbortSignal
  readonly fetch?: typeof fetch
  readonly onProgress: (progress: ModelDownloadProgress) => void
}): Promise<void> {
  if (options.offlineOnly) throw new Error('Offline mode blocks downloads. Install a verified local model pack.')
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
      maxBytes: file.bytes,
      expectedBytes: file.bytes,
      onBytes: (received) => report(installedBytes + received, false),
    })
    if (signal.aborted) throw new Error(DOWNLOAD_CANCELLED)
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

/** `AiBridge` over the engine's local models. `downloadModel` is the only network access. */
export function registerAiIpc(options: LocalPackOptions & {
  readonly ipcMain: IpcMain
  readonly getHost: () => EngineHost | null
  readonly modelsRoot: string
  readonly bundledModelsDir: string
  readonly runtimePath: string
  readonly fetch?: typeof fetch
}): void {
  const { ipcMain, getHost, modelsRoot, bundledModelsDir, runtimePath } = options
  const downloads = new Map<string, AbortController>()
  const transcriptions = new Map<string, AbortController>()

  ipcMain.handle(AI_MODELS_CHANNEL, async (): Promise<TranscriptionModel[]> => {
    const models = await requireHost(getHost).visionModels(modelsRoot)
    const result: TranscriptionModel[] = []
    for (const model of models) {
      const { id, label, licence, downloadBytes } = model
      if (options.offlineOnly) {
        const root = await resolveLocalModelPack(options, model)
        if (!root) continue
        result.push({ id, label, licence, installed: true, downloadBytes: 0,
          installedBytes: model.files.reduce((sum, file) => sum + file.bytes, 0),
          readOnly: root !== modelsRoot })
      } else {
        result.push({ id, label, licence, installed: model.installed, downloadBytes, installedBytes: model.installedBytes })
      }
    }
    return result
  })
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
        offlineOnly: options.offlineOnly,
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
    if (transcriptions.has(jobId)) throw new Error('Transcription job already running')
    const controller = new AbortController()
    transcriptions.set(jobId, controller)
    const { signal } = controller
    let timer: ReturnType<typeof setInterval> | undefined
    try {
      let packRoot = modelsRoot
      if (options.offlineOnly) {
        const model = (await host.visionModels(modelsRoot)).find((candidate) => candidate.id === request.modelId)
        signal.throwIfAborted()
        const root = model && await resolveLocalModelPack(options, model, signal)
        signal.throwIfAborted()
        if (!root) throw new Error('Offline mode requires a verified local speech model pack')
        packRoot = root
      }
      let polling = false
      timer = setInterval(() => {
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
      signal.throwIfAborted()
      const transcript = await host.transcribeMedia({
        jobId,
        path: path.resolve(request.absPath),
        modelsRoot: packRoot,
        runtimePath,
        modelId: request.modelId,
        language: request.language,
        allowOverBudget: request.allowOverBudget,
      })
      return JSON.parse(transcript) as NativeTranscript
    } finally {
      transcriptions.delete(jobId)
      clearInterval(timer)
    }
  })
  ipcMain.handle(AI_TRANSCRIBE_CANCEL_CHANNEL, async (_e, jobId: string): Promise<void> => {
    transcriptions.get(jobId)?.abort(new Error('cancelled'))
    await requireHost(getHost).transcribeCancel(jobId)
  })
  ipcMain.handle(
    AI_PAUSES_CHANNEL,
    (_e, transcript: NativeTranscript, minGapSeconds: number, window?: SourceSpan): Promise<SourceSpan[]> =>
      requireHost(getHost).transcriptPauses(JSON.stringify(transcript), minGapSeconds, window),
  )
  ipcMain.handle(AI_SONG_BEATS_CHANNEL, (_e, absPath: string): Promise<SongBeats | null> =>
    requireHost(getHost).songBeats(path.resolve(absPath), bundledModelsDir, runtimePath),
  )
  ipcMain.handle(AI_SCENE_CUTS_CHANNEL, (_e, absPath: string): Promise<readonly number[]> =>
    requireHost(getHost).sceneCuts(path.resolve(absPath)),
  )
}

const SUBTITLE_FORMATS: readonly SubtitleFileFormat[] = ['srt', 'vtt', 'ass']

function detectBomlessUtf16(bytes: Uint8Array): 'utf-16le' | 'utf-16be' | null {
  if (bytes.length < 4 || bytes.length % 2 !== 0) return null
  const limit = Math.min(bytes.length, 128)
  const pairs = limit / 2
  let evenZeros = 0
  let oddZeros = 0
  for (let i = 0; i < limit; i += 2) {
    if (bytes[i] === 0) evenZeros += 1
    if (bytes[i + 1] === 0) oddZeros += 1
  }
  if (oddZeros * 4 >= pairs && evenZeros === 0) return 'utf-16le'
  if (evenZeros * 4 >= pairs && oddZeros === 0) return 'utf-16be'
  return null
}

/** Decodes raw subtitle file bytes from UTF-8 (with/without BOM), UTF-16 LE/BE, or Windows-1252 fallback. */
export function decodeSubtitleBytes(bytes: Uint8Array): string {
  if (bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) {
    const rest = bytes.subarray(3)
    try {
      return new TextDecoder('utf-8', { fatal: true }).decode(rest)
    } catch {
      return new TextDecoder('windows-1252').decode(rest)
    }
  }
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe) {
    return new TextDecoder('utf-16le').decode(bytes.subarray(2))
  }
  if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
    return new TextDecoder('utf-16be').decode(bytes.subarray(2))
  }
  const bomless = detectBomlessUtf16(bytes)
  if (bomless) return new TextDecoder(bomless).decode(bytes)
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes)
  } catch {
    return new TextDecoder('windows-1252').decode(bytes)
  }
}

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
  readonly policy?: OperationPolicy
}): void {
  const { ipcMain, dialog, getHost, getWindow } = options
  const policy = options.policy ?? {}

  ipcMain.handle(CAPTIONS_OPEN_FILE_CHANNEL, async () => {
    const filePath = await pickOpenPath(dialog, getWindow(), [{ name: 'Subtitles', extensions: SUBTITLE_FORMATS }])
    if (!filePath) return null
    const format = subtitleFormat(path.extname(filePath))
    const rawBytes = await fs.readFile(filePath)
    const cues: readonly SubtitleCue[] = await requireHost(getHost).subtitlesParse(
      decodeSubtitleBytes(rawBytes),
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
      await authorize(policy, 'export')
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
      await authorize(policy, 'export')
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
