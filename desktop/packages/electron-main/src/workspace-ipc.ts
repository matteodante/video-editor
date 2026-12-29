import type { BrowserWindow, Dialog, IpcMain, SafeStorage, Shell } from 'electron'
import { randomUUID } from 'node:crypto'
import { createReadStream, existsSync, statSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import { Readable } from 'node:stream'
import type {
  AtomicWriteOptions,
  CheckedProjectWriteOptions,
  CloudAuthRequestOptions,
  CloudAuthResponse,
  CloudAuthStatus,
  ColorConfigDescription,
  ExportCapabilities,
  ExportJobRequest,
  ExportProgress,
  MediaFilmstripTile,
  MediaProbeResult,
  MediaProxyResult,
  MediaWaveformResult,
  NativeFileInfo,
  NativeSaveFileFilter,
  ShowItemInFolderResult,
  SmoothingMethodSpec,
  StabilizationProbeResult,
} from '@editor/host-bridge'
import {
  CLOUD_AUTH_REQUEST_CHANNEL,
  CLOUD_AUTH_SET_TOKEN_CHANNEL,
  CLOUD_AUTH_SIGN_OUT_CHANNEL,
  CLOUD_AUTH_STATUS_CHANNEL,
  COLOR_BUILTIN_CONFIGS_CHANNEL,
  COLOR_DESCRIBE_CONFIG_CHANNEL,
  EXPORT_CANCEL_CHANNEL,
  EXPORT_CAPABILITIES_CHANNEL,
  EXPORT_PROGRESS_CHANNEL,
  EXPORT_START_CHANNEL,
  FILES_MEDIA_URL_CHANNEL,
  FILES_PICK_DIR_CHANNEL,
  FILES_PICK_MEDIA_CHANNEL,
  FILES_PICK_OPEN_CHANNEL,
  FILES_PICK_SAVE_CHANNEL,
  FILES_SCAN_FOLDER_CHANNEL,
  FILES_SHOW_IN_FOLDER_CHANNEL,
  FILES_STAT_PATHS_CHANNEL,
  MEDIA_FILMSTRIP_CHANNEL,
  MEDIA_PROBE_CHANNEL,
  MEDIA_PROXY_CANCEL_CHANNEL,
  MEDIA_PROXY_DELETE_CHANNEL,
  MEDIA_PROXY_GENERATE_CHANNEL,
  MEDIA_PROXY_HAS_CHANNEL,
  MEDIA_PROXY_SET_PREVIEW_CHANNEL,
  MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
  MEDIA_THUMBNAIL_CHANNEL,
  MEDIA_WAVEFORM_CHANNEL,
  SHELL_OPEN_EXTERNAL_CHANNEL,
  STABILIZATION_METHODS_CHANNEL,
  STABILIZATION_PROBE_CHANNEL,
  WORKSPACE_CHOOSE_DIR_CHANNEL,
  WORKSPACE_ENSURE_DIR_CHANNEL,
  WORKSPACE_FORGET_DIR_CHANNEL,
  WORKSPACE_GET_STATE_CHANNEL,
  WORKSPACE_LIST_CHANNEL,
  WORKSPACE_READ_BYTES_CHANNEL,
  WORKSPACE_READ_TEXT_CHANNEL,
  WORKSPACE_REMOVE_CHANNEL,
  WORKSPACE_RESOLVE_PATH_CHANNEL,
  WORKSPACE_SELECT_DIR_CHANNEL,
  WORKSPACE_STAT_CHANNEL,
  WORKSPACE_WRITE_BYTES_CHANNEL,
  WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL,
  WORKSPACE_WRITE_TEXT_CHANNEL,
} from './channels'
import { registerWorkspaceWatchers } from './workspace-watchers-ipc'
import { isPathInside, retryOnBusy, sameFsPath, serveNativeMedia, type WorkspaceFs } from './workspace-fs'
import type { EngineHost } from './engine-host'
import { authorize, saveProject, workspaceWrite, type OperationPolicy } from './operation-policy'
const APP_MIME_TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.wasm': 'application/wasm',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.webp': 'image/webp',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.ttf': 'font/ttf',
  '.onnx': 'application/octet-stream',
  '.txt': 'text/plain; charset=utf-8',
  '.md': 'text/markdown; charset=utf-8',
}

export const APP_ISOLATION_HEADERS: Record<string, string> = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
  'Cross-Origin-Resource-Policy': 'same-origin',
}

const MEDIA_PICKER_EXTENSIONS = [
  'mp4', 'mov', 'm4v', 'mkv', 'webm', 'avi',
  'mp3', 'wav', 'aac', 'm4a', 'ogg', 'flac',
  'png', 'jpg', 'jpeg', 'webp', 'gif', 'svg', 'json', 'lottie', 'glb', 'gltf',
]

export function createAppProtocolHandler(options: {
  readonly uiDir: string
  readonly workspaceFs: WorkspaceFs
}): (request: Request) => Response {
  const uiDir = path.resolve(options.uiDir)
  return (request: Request): Response => {
    const url = new URL(request.url)
    const rawPathname = decodeURIComponent(url.pathname).replace(/^\/+/, '')
    if (rawPathname.startsWith('__native_media/')) {
      const token = rawPathname.slice('__native_media/'.length).split('/')[0] ?? ''
      return serveNativeMedia(request, options.workspaceFs.resolveMediaToken(token), APP_ISOLATION_HEADERS)
    }
    const file = path.extname(rawPathname) ? path.resolve(uiDir, rawPathname) : path.join(uiDir, 'index.html')
    if (!isPathInside(uiDir, file, path, false) || !existsSync(file) || !statSync(file).isFile()) {
      return new Response('Not found', { status: 404, headers: APP_ISOLATION_HEADERS })
    }
    const headers = {
      ...APP_ISOLATION_HEADERS,
      'Content-Type': APP_MIME_TYPES[path.extname(file).toLowerCase()] ?? 'application/octet-stream',
      'Content-Length': String(statSync(file).size),
    }
    return new Response(Readable.toWeb(createReadStream(file)) as unknown as ReadableStream<Uint8Array>, {
      status: 200,
      headers,
    })
  }
}

export function registerWorkspaceIpc(options: { policy?: OperationPolicy
  readonly ipcMain: IpcMain
  readonly dialog: Dialog
  readonly workspaceFs: WorkspaceFs
  readonly shell?: Pick<Shell, 'showItemInFolder'>
  readonly getWindow: () => BrowserWindow | null
  readonly getHost?: () => EngineHost | null
  readonly onWatchError?: (projectId: string, error: unknown) => void
}): { dispose(): void } {
  const { ipcMain, dialog, workspaceFs, shell, getWindow, getHost, onWatchError } = options
  const workspaceWatchers = registerWorkspaceWatchers({ ipcMain, workspaceFs, onWatchError })

  ipcMain.handle(WORKSPACE_GET_STATE_CHANNEL, () => workspaceFs.getState())
  ipcMain.handle(WORKSPACE_CHOOSE_DIR_CHANNEL, async () => {
    const win = getWindow()
    const picked = win
      ? await dialog.showOpenDialog(win, { properties: ['openDirectory', 'createDirectory'] })
      : await dialog.showOpenDialog({ properties: ['openDirectory', 'createDirectory'] })
    if (picked.canceled || picked.filePaths.length === 0) {
      return workspaceFs.getState()
    }
    const nextState = await workspaceFs.selectDirectory(picked.filePaths[0]!)
    workspaceWatchers.unwatchAll()
    return nextState
  })
  ipcMain.handle(WORKSPACE_SELECT_DIR_CHANNEL, async (_e, dirPath: string) => {
    const nextState = await workspaceFs.selectDirectory(dirPath)
    workspaceWatchers.unwatchAll()
    return nextState
  })
  ipcMain.handle(WORKSPACE_FORGET_DIR_CHANNEL, async (_e, dirPath: string) => {
    const prevActivePath = (await workspaceFs.getState()).activePath
    const nextState = await workspaceFs.forgetDirectory(dirPath)
    const activeChanged =
      prevActivePath !== nextState.activePath &&
      !(
        prevActivePath &&
        nextState.activePath &&
        sameFsPath(prevActivePath, nextState.activePath)
      )
    if (activeChanged) {
      workspaceWatchers.unwatchAll()
    }
    return nextState
  })
  ipcMain.handle(WORKSPACE_READ_BYTES_CHANNEL, (_e, relPath: string) =>
    workspaceFs.readBytes(relPath),
  )
  ipcMain.handle(
    WORKSPACE_READ_TEXT_CHANNEL,
    (_e, relPath: string, readOpts?: { readonly backupDir?: string; readonly optional?: boolean }) =>
      readOpts?.optional
        ? workspaceFs.readTextIfExists(relPath, readOpts)
        : workspaceFs.readText(relPath, readOpts),
  )
  ipcMain.handle(
    WORKSPACE_WRITE_BYTES_CHANNEL,
    (_e, relPath: string, data: Uint8Array, writeOpts?: AtomicWriteOptions) =>
      workspaceWrite(options.policy ?? {}, relPath, () => workspaceFs.writeBytes(relPath, new Uint8Array(data), writeOpts)),
  )
  ipcMain.handle(
    WORKSPACE_WRITE_TEXT_CHANNEL,
    (_e, relPath: string, text: string, writeOpts?: AtomicWriteOptions) =>
      workspaceWrite(options.policy ?? {}, relPath, () => workspaceFs.writeText(relPath, text, writeOpts)),
  )
  ipcMain.handle(
    WORKSPACE_WRITE_PROJECT_CHECKED_CHANNEL,
    (_e, relPath: string, text: string, writeOpts?: CheckedProjectWriteOptions) => {
      const activeHost = getHost?.() ?? null
      const lockedWriter = activeHost
        ? (absPath: string, projectJson: string, expectedBaseRevision?: number) =>
            activeHost.writeProjectJsonChecked(absPath, projectJson, expectedBaseRevision)
        : null
      return saveProject(options.policy ?? {}, () => workspaceFs.writeProjectJsonChecked(relPath, text, writeOpts, lockedWriter))
    },
  )
  ipcMain.handle(WORKSPACE_STAT_CHANNEL, (_e, relPath: string) => workspaceFs.stat(relPath))
  ipcMain.handle(WORKSPACE_LIST_CHANNEL, (_e, relPath: string) => workspaceFs.list(relPath))
  ipcMain.handle(WORKSPACE_ENSURE_DIR_CHANNEL, (_e, relPath: string) =>
    authorize(options.policy ?? {}, 'edit').then(() => workspaceFs.ensureDir(relPath)),
  )
  ipcMain.handle(
    WORKSPACE_REMOVE_CHANNEL,
    (_e, relPath: string, removeOpts?: { readonly recursive?: boolean }) =>
      authorize(options.policy ?? {}, 'edit').then(() => workspaceFs.remove(relPath, removeOpts)),
  )
  ipcMain.handle(WORKSPACE_RESOLVE_PATH_CHANNEL, (_e, relPath: string) =>
    workspaceFs.resolvePath(relPath),
  )

  ipcMain.handle(
    FILES_PICK_MEDIA_CHANNEL,
    async (_e, pickOpts?: { readonly multiple?: boolean }): Promise<NativeFileInfo[]> => {
      const win = getWindow()
      const properties: Array<'openFile' | 'multiSelections'> =
        pickOpts?.multiple === false ? ['openFile'] : ['openFile', 'multiSelections']
      const dialogOpts = {
        properties,
        filters: [{ name: 'Media Files', extensions: MEDIA_PICKER_EXTENSIONS }],
      }
      const res = win
        ? await dialog.showOpenDialog(win, dialogOpts)
        : await dialog.showOpenDialog(dialogOpts)
      if (res.canceled || res.filePaths.length === 0) return []
      const out: NativeFileInfo[] = []
      for (const filePath of res.filePaths) {
        try {
          const resolved = path.resolve(filePath)
          const s = await fs.stat(resolved)
          if (!s.isFile()) continue
          workspaceFs.registerAllowedMedia(resolved)
          out.push({
            path: resolved,
            name: path.basename(resolved),
            size: s.size,
            mtimeMs: s.mtimeMs,
          })
        } catch {
          // Skip unreadable files.
        }
      }
      return out
    },
  )

  ipcMain.handle(FILES_PICK_DIR_CHANNEL, async (): Promise<string | null> => {
    const win = getWindow()
    const res = win
      ? await dialog.showOpenDialog(win, { properties: ['openDirectory'] })
      : await dialog.showOpenDialog({ properties: ['openDirectory'] })
    if (res.canceled || res.filePaths.length === 0) return null
    return path.resolve(res.filePaths[0]!)
  })

  ipcMain.handle(
    FILES_PICK_OPEN_CHANNEL,
    async (_e, openOpts?: { readonly filters?: readonly NativeSaveFileFilter[] }): Promise<string | null> => {
      const win = getWindow()
      const dialogOpts = {
        properties: ['openFile' as const],
        filters: openOpts?.filters?.map((f) => ({ name: f.name, extensions: [...f.extensions] })),
      }
      const res = win ? await dialog.showOpenDialog(win, dialogOpts) : await dialog.showOpenDialog(dialogOpts)
      if (res.canceled || res.filePaths.length === 0) return null
      return path.resolve(res.filePaths[0]!)
    },
  )

  ipcMain.handle(
    FILES_PICK_SAVE_CHANNEL,
    (
      _e,
      saveOpts?: { readonly defaultPath?: string; readonly filters?: readonly NativeSaveFileFilter[] },
    ): Promise<string | null> => pickSavePath(dialog, getWindow(), saveOpts),
  )

  ipcMain.handle(FILES_STAT_PATHS_CHANNEL, (_e, paths: readonly string[]) =>
    workspaceFs.statPaths(paths),
  )
  ipcMain.handle(
    FILES_SCAN_FOLDER_CHANNEL,
    (_e, dirPath: string, fileNames: readonly string[]) =>
      workspaceFs.scanFolderForMedia(dirPath, fileNames),
  )
  ipcMain.handle(FILES_MEDIA_URL_CHANNEL, (_e, absPath: string) =>
    workspaceFs.mediaUrlForPath(absPath),
  )

  ipcMain.handle(FILES_SHOW_IN_FOLDER_CHANNEL, async (_e, rawPath: string): Promise<ShowItemInFolderResult> => {
    const isInvalid =
      typeof rawPath !== 'string' || rawPath.trim().length === 0 ||
      /[\u0000-\u001f\u007f]/.test(rawPath) || /^(\\\\|\/\/)/.test(rawPath) || !path.isAbsolute(rawPath)
    if (isInvalid) return { ok: false, error: 'invalid_path' }
    const resolved = path.resolve(rawPath)
    if (/^(\\\\|\/\/)/.test(resolved)) return { ok: false, error: 'invalid_path' }
    try { await fs.stat(resolved) } catch { return { ok: false, error: 'not_found' } }
    if (process.env.EDITOR_SKIP_NATIVE_SHELL !== '1') {
      if (!shell?.showItemInFolder) return { ok: false, error: 'unavailable' }
      shell.showItemInFolder(resolved)
    }
    return { ok: true }
  })

  return {
    dispose: () => {
      workspaceWatchers.dispose()
    },
  }
}

/** Asks where to save; `EDITOR_SAVE_DIALOG_PATH` answers without a dialog (automation). `null` when cancelled. */
export async function pickSavePath(
  dialog: Dialog,
  win: BrowserWindow | null,
  saveOpts?: { readonly defaultPath?: string; readonly filters?: readonly NativeSaveFileFilter[] },
): Promise<string | null> {
  const overridePath = process.env.EDITOR_SAVE_DIALOG_PATH?.trim()
  if (overridePath) {
    return path.resolve(overridePath)
  }
  const dialogOpts = {
    defaultPath: saveOpts?.defaultPath,
    filters: saveOpts?.filters?.map((f) => ({ name: f.name, extensions: [...f.extensions] })),
  }
  const res = win ? await dialog.showSaveDialog(win, dialogOpts) : await dialog.showSaveDialog(dialogOpts)
  if (res.canceled || !res.filePath) return null
  return path.resolve(res.filePath)
}

/** Asks for one file; `EDITOR_OPEN_DIALOG_PATH` answers without a dialog (automation). `null` when cancelled. */
export async function pickOpenPath(
  dialog: Dialog,
  win: BrowserWindow | null,
  filters: readonly NativeSaveFileFilter[],
): Promise<string | null> {
  const overridePath = process.env.EDITOR_OPEN_DIALOG_PATH?.trim()
  if (overridePath) {
    return path.resolve(overridePath)
  }
  const dialogOpts = {
    properties: ['openFile' as const],
    filters: filters.map((f) => ({ name: f.name, extensions: [...f.extensions] })),
  }
  const res = win ? await dialog.showOpenDialog(win, dialogOpts) : await dialog.showOpenDialog(dialogOpts)
  if (res.canceled || res.filePaths.length === 0) return null
  return path.resolve(res.filePaths[0]!)
}

function sanitizeCacheId(mediaId: string): string {
  const cleaned = mediaId.replace(/[^a-zA-Z0-9._-]/g, '_')
  return cleaned.length > 0 ? cleaned : 'media'
}

export function registerMediaIpc(options: { policy?: OperationPolicy
  readonly ipcMain: IpcMain
  readonly workspaceFs: WorkspaceFs
  readonly getHost: () => EngineHost | null
}): void {
  const { ipcMain, workspaceFs, getHost } = options
  const requireHost = (): EngineHost => {
    const h = getHost()
    if (!h) throw new Error('EngineHost is not initialized')
    return h
  }

  ipcMain.handle(MEDIA_PROBE_CHANNEL, (_e, absPath: string) =>
    requireHost().probeMedia(path.resolve(absPath)) as unknown as Promise<MediaProbeResult>,
  )

  ipcMain.handle(
    MEDIA_THUMBNAIL_CHANNEL,
    async (
      _e,
      mediaId: string,
      absPath: string,
      atSeconds: number,
      width = 320,
      height = 180,
    ): Promise<string> => {
      const safeId = sanitizeCacheId(mediaId)
      const ms = Math.max(0, Math.round(atSeconds * 1000))
      const outPath = path.join(workspaceFs.getCacheDir(), 'thumbnails', `${safeId}_${ms}_${width}x${height}.png`)
      const written = existsSync(outPath)
        ? outPath
        : await requireHost().extractThumbnail(path.resolve(absPath), atSeconds, width, height, outPath)
      return workspaceFs.mediaUrlForPath(written)
    },
  )

  ipcMain.handle(
    MEDIA_FILMSTRIP_CHANNEL,
    async (
      _e,
      mediaId: string,
      absPath: string,
      timestamps: readonly number[],
      tileWidth = 160,
      tileHeight = 90,
    ): Promise<readonly MediaFilmstripTile[]> => {
      const safeId = sanitizeCacheId(mediaId)
      const outDir = path.join(workspaceFs.getCacheDir(), 'filmstrips', safeId)
      const tiles = await requireHost().extractFilmstrip(
        path.resolve(absPath),
        timestamps,
        tileWidth,
        tileHeight,
        outDir,
      )
      return tiles.map((tile) => ({
        timestamp: tile.timestamp,
        width: tile.width,
        height: tile.height,
        url: workspaceFs.mediaUrlForPath(tile.path),
      }))
    },
  )

  const proxyPathFor = (mediaId: string): string =>
    path.join(workspaceFs.getCacheDir(), 'proxies', `${sanitizeCacheId(mediaId)}.mp4`)

  ipcMain.handle(
    MEDIA_PROXY_GENERATE_CHANNEL,
    async (_e, mediaId: string, sourcePath: string): Promise<MediaProxyResult> => {
      await authorize(options.policy ?? {}, 'edit')
      const outPath = proxyPathFor(mediaId)
      return requireHost().generateProxy(mediaId, path.resolve(sourcePath), outPath)
    },
  )

  ipcMain.handle(MEDIA_PROXY_CANCEL_CHANNEL, async (_e, mediaId: string): Promise<void> => {
    await requireHost().cancelProxy(mediaId)
  })

  ipcMain.handle(MEDIA_PROXY_HAS_CHANNEL, async (_e, mediaId: string): Promise<string | null> => {
    const candidate = proxyPathFor(mediaId)
    try {
      const s = await fs.stat(candidate)
      return s.isFile() && s.size > 0 ? candidate : null
    } catch {
      return null
    }
  })

  ipcMain.handle(MEDIA_PROXY_DELETE_CHANNEL, async (_e, mediaId: string): Promise<void> => {
    await getHost()?.cancelProxy(mediaId).catch(() => {})
    await retryOnBusy(() => fs.rm(proxyPathFor(mediaId), { force: true }))
  })

  ipcMain.handle(MEDIA_PROXY_SET_PREVIEW_CHANNEL, (_e, proxies: Record<string, string>): void => {
    getHost()?.setProxies(proxies)
  })

  ipcMain.handle(
    MEDIA_WAVEFORM_CHANNEL,
    async (_e, absPath: string, samplesPerSecond?: number): Promise<MediaWaveformResult> =>
      requireHost().extractWaveform(path.resolve(absPath), samplesPerSecond),
  )

  ipcMain.handle(
    MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
    async (
      _e,
      projectJson: string,
      frame: number,
      mediaFiles?: Record<string, string>,
      renderOptions?: { readonly width?: number; readonly height?: number },
    ): Promise<string> => {
      await authorize(options.policy ?? {}, 'export')
      return requireHost().renderProjectFrame(projectJson, frame, mediaFiles, renderOptions)
    },
  )

  ipcMain.handle(EXPORT_CAPABILITIES_CHANNEL, async (): Promise<ExportCapabilities> =>
    requireHost().exportCapabilities(),
  )

  ipcMain.handle(COLOR_BUILTIN_CONFIGS_CHANNEL, async (): Promise<string[]> =>
    requireHost().builtinColorConfigs(),
  )

  ipcMain.handle(COLOR_DESCRIBE_CONFIG_CHANNEL, async (_e, config: string): Promise<ColorConfigDescription> =>
    requireHost().describeColorConfig(String(config)),
  )

  ipcMain.handle(EXPORT_START_CHANNEL, async (_e, req: ExportJobRequest): Promise<string> =>
    authorize(options.policy ?? {}, 'export').then(() => requireHost().startExport({ ...req, outPath: path.resolve(req.outPath) })),
  )

  ipcMain.handle(EXPORT_PROGRESS_CHANNEL, async (_e, jobId: string): Promise<ExportProgress> =>
    (await requireHost().exportProgress(jobId)) as unknown as ExportProgress,
  )

  ipcMain.handle(EXPORT_CANCEL_CHANNEL, async (_e, jobId: string): Promise<boolean> =>
    requireHost().cancelExport(jobId),
  )

  ipcMain.handle(STABILIZATION_METHODS_CHANNEL, async (): Promise<readonly SmoothingMethodSpec[]> =>
    (await requireHost().stabilizationMethods()) as readonly SmoothingMethodSpec[],
  )

  ipcMain.handle(
    STABILIZATION_PROBE_CHANNEL,
    async (_e, absPath: string): Promise<StabilizationProbeResult> =>
      (await requireHost().probeStabilization(path.resolve(absPath))) as unknown as StabilizationProbeResult,
  )
}

interface StoredCloudSession {
  token: string
  email?: string
  origin?: string
}

const DEFAULT_CLOUD_ORIGIN = ''
const CLOUD_TOKEN_PLACEHOLDER = 'held-by-the-desktop-app'
const MAX_CLOUD_BODY_BYTES = 1024 * 1024
const MAX_CLOUD_RESPONSE_BYTES = 16 * 1024 * 1024
const CLOUD_REQUEST_TIMEOUT_MS = 30_000
const CLOUD_SIGN_OUT_TIMEOUT_MS = 5000
const ALLOWED_CLOUD_METHODS = new Set(['GET', 'POST', 'DELETE'])
const BASE_ALLOWED_CLOUD_FORWARDED_HEADERS = ['accept', 'content-type'] as const
const DEVICE_CODE_PATH = '/api/auth/device/code'
const DEVICE_TOKEN_PATH = '/api/auth/device/token'
const SIGN_OUT_PATH = '/api/auth/sign-out'

export interface SafeStorageLike
  extends Pick<SafeStorage, 'isEncryptionAvailable' | 'encryptString' | 'decryptString'> {
  getSelectedStorageBackend?(): string
}

function isLocalhostOrigin(url: URL): boolean {
  return (
    url.protocol === 'http:' &&
    (url.hostname === '127.0.0.1' || url.hostname === 'localhost' || url.hostname === '[::1]')
  )
}

async function readResponseTextBounded(res: Response, maxBytes: number): Promise<string> {
  const lenHeader = res.headers.get('content-length')
  if (lenHeader !== null) {
    const parsedLen = Number(lenHeader)
    if (Number.isFinite(parsedLen) && parsedLen > maxBytes) {
      throw new Error('Cloud response exceeded maximum size')
    }
  }
  if (!res.body) {
    const text = await res.text()
    if (Buffer.byteLength(text, 'utf8') > maxBytes) {
      throw new Error('Cloud response exceeded maximum size')
    }
    return text
  }
  const reader = res.body.getReader()
  const chunks: Uint8Array[] = []
  let total = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      total += value.byteLength
      if (total > maxBytes) {
        await reader.cancel().catch(() => undefined)
        throw new Error('Cloud response exceeded maximum size')
      }
      chunks.push(value)
    }
  } finally {
    reader.releaseLock()
  }
  return Buffer.concat(chunks, total).toString('utf8')
}

export function registerShellAndCloudAuthIpc(options: {
  readonly ipcMain: IpcMain
  readonly shell: Pick<Shell, 'openExternal'>
  readonly safeStorage: SafeStorageLike
  readonly userDataDir: string
  readonly offlineOnly?: boolean
  readonly cloudOrigin?: string
  readonly cloudForwardedHeaders?: readonly string[]
  readonly fetch?: typeof fetch
  readonly platform?: NodeJS.Platform
}): void {
  const { ipcMain, shell, safeStorage, userDataDir } = options
  const doFetch = options.fetch ?? fetch
  const platform = options.platform ?? process.platform
  const allowedForwardedHeaders = new Set<string>([
    ...BASE_ALLOWED_CLOUD_FORWARDED_HEADERS,
    ...(options.cloudForwardedHeaders ?? []).map((h) => h.toLowerCase()),
  ])
  const tokenFile = path.join(userDataDir, 'cloud-auth.bin')
  let memorySession: StoredCloudSession | null = null
  let sessionLoaded = false
  let sessionEpoch = 0
  let loadPromise: Promise<StoredCloudSession | null> | null = null

  const cloudOrigin = (() => {
    if (options.offlineOnly) return ''
    const raw = (options.cloudOrigin ?? process.env.EDITOR_CLOUD_URL)?.trim()
    if (!raw) return DEFAULT_CLOUD_ORIGIN
    try {
      const parsed = new URL(raw)
      if (parsed.protocol === 'https:' || isLocalhostOrigin(parsed)) {
        return parsed.origin
      }
      return DEFAULT_CLOUD_ORIGIN
    } catch {
      return DEFAULT_CLOUD_ORIGIN
    }
  })()

  const canEncrypt = (probeDarwinKeychain = true): boolean => {
    if (safeStorage.getSelectedStorageBackend?.() === 'basic_text') return false
    // On macOS, Electron's safeStorage.isEncryptionAvailable() calls Chromium's
    // OSCrypt::IsEncryptionAvailable(), which synchronously reads Keychain and opens
    // a password modal on unsigned/rebuilt apps.
    if (!probeDarwinKeychain && platform === 'darwin') return true
    return safeStorage.isEncryptionAvailable()
  }

  const hasTokenFile = async (): Promise<boolean> => {
    try {
      await fs.access(tokenFile)
      return true
    } catch {
      return false
    }
  }

  const storeSession = async (session: StoredCloudSession): Promise<void> => {
    sessionEpoch += 1
    sessionLoaded = true
    loadPromise = null
    const scoped: StoredCloudSession = { ...session, origin: cloudOrigin }
    memorySession = scoped
    if (!canEncrypt()) return
    await fs.mkdir(path.dirname(tokenFile), { recursive: true })
    const encrypted = safeStorage.encryptString(JSON.stringify(scoped))
    const tmpFile = `${tokenFile}.${randomUUID()}.tmp`
    await fs.writeFile(tmpFile, encrypted, { mode: 0o600 })
    await fs.rename(tmpFile, tokenFile)
  }

  const forgetSession = async (): Promise<void> => {
    sessionEpoch += 1
    sessionLoaded = true
    loadPromise = null
    memorySession = null
    await fs.rm(tokenFile, { force: true })
  }

  const readSession = async (): Promise<StoredCloudSession | null> => {
    if (sessionLoaded) return memorySession
    if (loadPromise) return loadPromise
    const epoch = sessionEpoch
    loadPromise = (async () => {
      let cipher: Buffer
      try {
        cipher = await fs.readFile(tokenFile)
      } catch {
        if (sessionEpoch === epoch) sessionLoaded = true
        return memorySession
      }
      if (sessionEpoch !== epoch) return memorySession
      if (!canEncrypt()) {
        if (sessionEpoch === epoch) sessionLoaded = true
        return memorySession
      }
      try {
        const json = safeStorage.decryptString(cipher)
        if (sessionEpoch !== epoch) return memorySession
        const parsed = JSON.parse(json) as Partial<StoredCloudSession>
        const originMatches = !parsed.origin || parsed.origin === cloudOrigin
        if (typeof parsed.token === 'string' && parsed.token.length > 0 && originMatches) {
          sessionLoaded = true
          memorySession = {
            token: parsed.token,
            ...(typeof parsed.email === 'string' && parsed.email ? { email: parsed.email } : {}),
            origin: cloudOrigin,
          }
          return memorySession
        }
        await forgetSession()
      } catch {
        if (sessionEpoch === epoch) await forgetSession()
      }
      return memorySession
    })().finally(() => {
      loadPromise = null
    })
    return loadPromise
  }

  const resolveAllowedRoute = (
    rawUrl: string,
    method: string,
  ): { kind: 'api' | 'device-code' | 'device-token' | 'sign-out'; url: URL } => {
    if (!cloudOrigin) {
      throw new Error('Refusing cloud request when cloudOrigin is not configured')
    }
    if (!ALLOWED_CLOUD_METHODS.has(method)) {
      throw new Error(`Refusing disallowed cloud method: ${method}`)
    }
    if (
      typeof rawUrl !== 'string' ||
      !rawUrl.startsWith('/') ||
      rawUrl.startsWith('//') ||
      /[\u0000-\u001f\u007f]/.test(rawUrl)
    ) {
      throw new Error('Refusing non-relative cloud request path')
    }
    if (/%2e|%2f|%5c|%25/i.test(rawUrl)) {
      throw new Error('Refusing encoded path characters in cloud request path')
    }
    let resolvedUrl: URL
    try {
      resolvedUrl = new URL(rawUrl, cloudOrigin)
    } catch {
      throw new Error('Refusing invalid cloud request path')
    }
    if (resolvedUrl.origin !== cloudOrigin) {
      throw new Error(`Refusing cross-origin cloud request to ${resolvedUrl.origin}`)
    }
    if (resolvedUrl.protocol !== 'https:' && !isLocalhostOrigin(resolvedUrl)) {
      throw new Error(`Refusing unencrypted cloud request to ${resolvedUrl.origin}`)
    }
    if (method === 'POST' && resolvedUrl.pathname === DEVICE_CODE_PATH && resolvedUrl.search === '') {
      return { kind: 'device-code', url: resolvedUrl }
    }
    if (method === 'POST' && resolvedUrl.pathname === DEVICE_TOKEN_PATH && resolvedUrl.search === '') {
      return { kind: 'device-token', url: resolvedUrl }
    }
    if (method === 'POST' && resolvedUrl.pathname === SIGN_OUT_PATH && resolvedUrl.search === '') {
      return { kind: 'sign-out', url: resolvedUrl }
    }
    if (resolvedUrl.pathname.startsWith('/v1/')) {
      return { kind: 'api', url: resolvedUrl }
    }
    throw new Error(`Refusing disallowed cloud route: ${resolvedUrl.pathname}`)
  }

  ipcMain.handle(SHELL_OPEN_EXTERNAL_CHANNEL, async (_e, rawUrl: string): Promise<void> => {
    if (options.offlineOnly) throw new Error('Offline mode blocks external links')
    const parsed = new URL(String(rawUrl ?? ''))
    if (parsed.protocol !== 'https:') {
      throw new Error(`Refusing non-HTTPS external URL: ${parsed.protocol}`)
    }
    await shell.openExternal(parsed.toString())
  })

  const cachedStatus = (): CloudAuthStatus | null => {
    if (memorySession !== null) {
      return {
        signedIn: true,
        ...(memorySession.email ? { email: memorySession.email } : {}),
      }
    }
    return sessionLoaded ? { signedIn: false } : null
  }

  ipcMain.handle(CLOUD_AUTH_STATUS_CHANNEL, async (): Promise<CloudAuthStatus> => {
    if (options.offlineOnly) return { signedIn: false }
    const cached = cachedStatus()
    if (cached !== null) return cached
    const hasFile = await hasTokenFile()
    const cachedAfter = cachedStatus()
    if (cachedAfter !== null) return cachedAfter
    return { signedIn: hasFile && canEncrypt(false) }
  })

  ipcMain.handle(CLOUD_AUTH_SET_TOKEN_CHANNEL, async (): Promise<void> => {
    throw new Error('Cloud tokens are managed exclusively by the main process device flow')
  })

  ipcMain.handle(CLOUD_AUTH_SIGN_OUT_CHANNEL, async (): Promise<void> => {
    if (options.offlineOnly) return
    const sess = await readSession()
    await forgetSession()
    if (!sess) return
    try {
      await doFetch(`${cloudOrigin}${SIGN_OUT_PATH}`, {
        method: 'POST',
        headers: {
          authorization: `Bearer ${sess.token}`,
          'content-type': 'application/json',
        },
        body: '{}',
        redirect: 'error',
        signal: AbortSignal.timeout(CLOUD_SIGN_OUT_TIMEOUT_MS),
      })
    } catch {
      // Best-effort remote revocation; local session is already removed.
    }
  })

  ipcMain.handle(
    CLOUD_AUTH_REQUEST_CHANNEL,
    async (_e, rawUrl: string, init?: CloudAuthRequestOptions): Promise<CloudAuthResponse> => {
      const method = (init?.method ?? 'GET').toUpperCase()
      const { kind, url: resolvedUrl } = resolveAllowedRoute(rawUrl, method)
      if (init?.body !== undefined) {
        if (typeof init.body !== 'string' || Buffer.byteLength(init.body) > MAX_CLOUD_BODY_BYTES) {
          throw new Error('Refusing oversized or non-text cloud request body')
        }
      }

      const headers = new Headers()
      if (init?.headers) {
        for (const [key, value] of Object.entries(init.headers)) {
          const lower = key.toLowerCase()
          if (allowedForwardedHeaders.has(lower) && typeof value === 'string') {
            headers.set(lower, value)
          }
        }
      }

      if (kind === 'api' || kind === 'sign-out') {
        const sess = await readSession()
        if (!sess) {
          return {
            status: 401,
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ error: 'unauthorized', message: 'Not signed in' }),
          }
        }
        headers.set('authorization', `Bearer ${sess.token}`)
      }

      const res = await doFetch(resolvedUrl.toString(), {
        method,
        headers,
        redirect: 'error',
        signal: AbortSignal.timeout(CLOUD_REQUEST_TIMEOUT_MS),
        ...(init?.body !== undefined ? { body: init.body } : {}),
      })
      let bodyText = await readResponseTextBounded(res, MAX_CLOUD_RESPONSE_BYTES)
      if ((kind === 'api' || kind === 'sign-out') && res.status === 401) {
        await forgetSession()
      } else if (kind === 'sign-out' && res.ok) {
        await forgetSession()
      } else if (kind === 'device-token' && res.ok) {
        try {
          const parsed = JSON.parse(bodyText) as { access_token?: unknown; email?: unknown }
          if (typeof parsed.access_token === 'string' && parsed.access_token.length > 0) {
            await storeSession({
              token: parsed.access_token,
              ...(typeof parsed.email === 'string' && parsed.email ? { email: parsed.email } : {}),
            })
            bodyText = JSON.stringify({ ...parsed, access_token: CLOUD_TOKEN_PLACEHOLDER })
          }
        } catch {
          // Non-JSON response: return as-is.
        }
      }

      const outHeaders: Record<string, string> = {}
      res.headers.forEach((v, k) => {
        const lower = k.toLowerCase()
        if (lower === 'set-cookie') return
        outHeaders[lower] = v
      })
      return {
        status: res.status,
        headers: outHeaders,
        body: bodyText,
      }
    },
  )
}
