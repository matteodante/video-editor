import { createHash } from 'node:crypto'
import { createReadStream, existsSync, statSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import { Readable } from 'node:stream'
import type {
  AtomicWriteOptions,
  CheckedProjectWriteOptions,
  NativeFileInfo,
  WorkspaceDirEntry,
  WorkspaceEntryStat,
  WorkspaceState,
} from '@editor/host-bridge'

const WORKSPACE_CONFIG_FILE = 'workspace-config.json'
const DEFAULT_MAX_BACKUPS = 5
const MAX_SCAN_DEPTH = 12
const SKIP_SCAN_DIRS = new Set(['.git', 'node_modules', '.Trash', '.Trashes', '$RECYCLE.BIN', 'System Volume Information'])

interface WorkspaceConfigFile {
  activePath: string | null
  recentPaths: string[]
}

export type LockedProjectJsonWriter = (
  absPath: string,
  projectJson: string,
  expectedBaseRevision?: number,
) => Promise<number>

export interface WorkspaceFsOptions {
  readonly userDataDir: string
  readonly cacheDir: string
  readonly scheme: string
  readonly defaultWorkspace?: string | null
  readonly getLockedProjectWriter?: () => LockedProjectJsonWriter | null
}

const STREAM_MIME_TYPES: Record<string, string> = {
  '.mp4': 'video/mp4',
  '.m4v': 'video/mp4',
  '.mov': 'video/quicktime',
  '.mkv': 'video/x-matroska',
  '.webm': 'video/webm',
  '.avi': 'video/x-msvideo',
  '.mp3': 'audio/mpeg',
  '.wav': 'audio/wav',
  '.aac': 'audio/aac',
  '.m4a': 'audio/mp4',
  '.ogg': 'audio/ogg',
  '.flac': 'audio/flac',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.gif': 'image/gif',
  '.svg': 'image/svg+xml',
  '.json': 'application/json; charset=utf-8',
  '.srt': 'text/plain; charset=utf-8',
  '.vtt': 'text/vtt; charset=utf-8',
}

let tmpSeq = 0

const BUSY_RETRY_DELAYS_MS = [15, 30, 60, 100, 150]

function isBusyFsError(err: unknown): boolean {
  const code = (err as NodeJS.ErrnoException | undefined)?.code
  return code === 'EBUSY' || code === 'EPERM'
}

export async function retryOnBusy<T>(fn: () => Promise<T>): Promise<T> {
  let attempt = 0
  while (true) {
    try {
      return await fn()
    } catch (err) {
      if (!isBusyFsError(err) || attempt >= BUSY_RETRY_DELAYS_MS.length) {
        throw err
      }
      const delay = BUSY_RETRY_DELAYS_MS[attempt++]!
      await new Promise((r) => setTimeout(r, delay))
    }
  }
}

export function sameFsPath(a: string, b: string, isWin32 = process.platform === 'win32'): boolean {
  return isWin32 ? a.toLowerCase() === b.toLowerCase() : a === b
}

export function isPathInside(
  rootDir: string,
  targetPath: string,
  pathApi: Pick<typeof path, 'resolve' | 'relative' | 'isAbsolute' | 'sep'> = path,
  allowEqual = true,
): boolean {
  const root = pathApi.resolve(rootDir)
  const target = pathApi.resolve(targetPath)
  const rel = pathApi.relative(root, target)
  if (rel === '') return allowEqual
  return rel !== '..' && !rel.startsWith(`..${pathApi.sep}`) && !pathApi.isAbsolute(rel)
}

const ALLOWED_SESSION_EXTENSIONS = new Set(['.json', '.ndjson'])

export function assertWorkspaceSessionPath(
  workspaceRoot: string,
  targetPath: string,
  pathApi: Pick<typeof path, 'resolve' | 'relative' | 'isAbsolute' | 'extname' | 'sep'> = path,
): string {
  if (typeof workspaceRoot !== 'string' || workspaceRoot.trim().length === 0) {
    throw new Error('No active workspace directory')
  }
  if (typeof targetPath !== 'string' || targetPath.trim().length === 0 || targetPath.includes('\0')) {
    throw new Error('Session path must be a non-empty valid file path')
  }
  const resolved = pathApi.resolve(workspaceRoot, targetPath)
  if (!isPathInside(workspaceRoot, resolved, pathApi, false)) {
    throw new Error(`Session path escapes workspace root: ${targetPath}`)
  }
  const ext = pathApi.extname(resolved).toLowerCase()
  if (!ALLOWED_SESSION_EXTENSIONS.has(ext)) {
    throw new Error(`Unsupported session path extension: ${ext || '<none>'}`)
  }
  return resolved
}

export function resolveRelativeInside(
  rootDir: string,
  relPath: string,
  pathApi: Pick<typeof path, 'resolve' | 'relative' | 'isAbsolute' | 'sep'> = path,
): string {
  const root = pathApi.resolve(rootDir)
  if (
    pathApi.isAbsolute(relPath) ||
    relPath.startsWith('/') ||
    relPath.startsWith('\\') ||
    /^[a-zA-Z]:/.test(relPath)
  ) {
    throw new Error(`Workspace relative path cannot be absolute: ${relPath}`)
  }
  const normalized = relPath.replace(/\\/g, '/')
  if (!normalized || normalized === '.') {
    return root
  }
  const target = pathApi.resolve(root, normalized)
  if (!isPathInside(root, target, pathApi, true)) {
    throw new Error(`Path escapes workspace root: ${relPath}`)
  }
  return target
}

async function fsyncParentDir(absPath: string): Promise<void> {
  if (process.platform === 'win32') return
  try {
    const fh = await fs.open(path.dirname(absPath), 'r')
    try {
      await fh.sync()
    } finally {
      await fh.close()
    }
  } catch {
    // Best-effort directory durability on POSIX filesystems that support dir fsync.
  }
}

export async function writeFileAtomic(absPath: string, data: Uint8Array | string): Promise<void> {
  const dir = path.dirname(absPath)
  await fs.mkdir(dir, { recursive: true })
  tmpSeq += 1
  const tmpPath = `${absPath}.tmp.${process.pid}.${tmpSeq}`
  const bytes = typeof data === 'string' ? Buffer.from(data, 'utf8') : data
  const fh = await fs.open(tmpPath, 'w')
  try {
    await fh.writeFile(bytes)
    await fh.sync()
  } catch (err) {
    await fh.close().catch(() => {})
    await fs.rm(tmpPath, { force: true }).catch(() => {})
    throw err
  }
  await fh.close()
  try {
    await retryOnBusy(() => fs.rename(tmpPath, absPath))
  } catch (err) {
    await fs.rm(tmpPath, { force: true }).catch(() => {})
    throw err
  }
  await fsyncParentDir(absPath)
}

class WorkspaceRevisionConflictError extends Error {
  readonly kind = 'revision_conflict' as const
  readonly expected: number
  readonly actual: number

  constructor(expected: number, actual: number) {
    super(
      `revision conflict: expected ${expected}, found ${actual} ({"code":"revisionConflict","expected":${expected},"actual":${actual}})`,
    )
    this.name = 'RevisionConflictError'
    this.expected = expected
    this.actual = actual
  }
}

function parseJsonRevision(text: string): number | null {
  try {
    const parsed = JSON.parse(text) as { revision?: unknown }
    if (
      parsed &&
      typeof parsed === 'object' &&
      typeof parsed.revision === 'number' &&
      Number.isFinite(parsed.revision)
    ) {
      return Math.floor(parsed.revision)
    }
    return null
  } catch {
    return null
  }
}

async function writeBackupSnapshot(
  absPath: string,
  existing: Uint8Array,
  backupDirAbs: string,
  maxBackups: number,
): Promise<void> {
  if (existing.byteLength === 0) return
  if (absPath.endsWith('.json')) {
    try {
      JSON.parse(Buffer.from(existing).toString('utf8'))
    } catch {
      return
    }
  }
  await fs.mkdir(backupDirAbs, { recursive: true })
  const ext = path.extname(absPath) || '.bak'
  const stem = path.basename(absPath, ext)
  const stamp = new Date().toISOString().replace(/[:.]/g, '-')
  tmpSeq += 1
  const backupName = `${stem}-${stamp}-${String(tmpSeq).padStart(4, '0')}${ext}`
  await writeFileAtomic(path.join(backupDirAbs, backupName), existing)

  const entries = await fs.readdir(backupDirAbs, { withFileTypes: true })
  const matching = entries
    .filter((entry) => entry.isFile() && entry.name.startsWith(`${stem}-`) && entry.name.endsWith(ext))
    .map((entry) => entry.name)
    .sort()
  const excess = matching.length - Math.max(1, maxBackups)
  if (excess > 0) {
    for (const stale of matching.slice(0, excess)) {
      await retryOnBusy(() => fs.rm(path.join(backupDirAbs, stale), { force: true })).catch(() => {})
    }
  }
}

async function rotateBackup(
  absPath: string,
  backupDirAbs: string,
  maxBackups: number,
): Promise<void> {
  if (!existsSync(absPath)) return
  let existing: Uint8Array
  try {
    existing = await fs.readFile(absPath)
  } catch {
    return
  }
  await writeBackupSnapshot(absPath, existing, backupDirAbs, maxBackups)
}

export class WorkspaceFs {
  readonly userDataDir: string
  readonly cacheDir: string
  readonly scheme: string
  private readonly defaultWorkspace: string | null
  private readonly getLockedProjectWriter?: () => LockedProjectJsonWriter | null
  private readonly configPath: string
  private readonly mediaRegistry = new Map<string, string>()
  private readonly allowedMediaPaths = new Set<string>()
  private readonly writeQueues = new Map<string, Promise<void>>()
  private config: WorkspaceConfigFile | null = null
  private initPromise: Promise<void> | null = null
  private backgroundInit: Promise<void> | null = null

  trackBackgroundInit(task: Promise<void>): void {
    const prev = this.backgroundInit
    const combined = (prev ? prev.then(() => task, () => task) : task).then(
      () => undefined,
      () => undefined,
    )
    this.backgroundInit = combined
    void combined.finally(() => {
      if (this.backgroundInit === combined) this.backgroundInit = null
    })
  }

  private async ensureReadyForRead(): Promise<void> {
    await this.ensureInitialized()
    if (this.backgroundInit) await this.backgroundInit
  }

  constructor(options: WorkspaceFsOptions) {
    this.userDataDir = path.resolve(options.userDataDir)
    this.cacheDir = path.resolve(options.cacheDir)
    this.scheme = options.scheme
    this.defaultWorkspace = options.defaultWorkspace ? path.resolve(options.defaultWorkspace) : null
    this.getLockedProjectWriter = options.getLockedProjectWriter
    this.configPath = path.join(this.userDataDir, WORKSPACE_CONFIG_FILE)
  }

  async ensureInitialized(): Promise<WorkspaceState> {
    if (!this.initPromise) {
      this.initPromise = (async () => {
        await fs.mkdir(this.userDataDir, { recursive: true })
        await fs.mkdir(this.cacheDir, { recursive: true })
        if (!this.config) {
          const loaded = await this.loadConfig()
          if (loaded.activePath && existsSync(loaded.activePath)) {
            this.config = loaded
          } else if (this.defaultWorkspace) {
            await fs.mkdir(this.defaultWorkspace, { recursive: true })
            const recentPaths = loaded.recentPaths.some((p) => sameFsPath(p, this.defaultWorkspace!))
              ? loaded.recentPaths
              : [this.defaultWorkspace, ...loaded.recentPaths].slice(0, 10)
            this.config = { activePath: this.defaultWorkspace, recentPaths }
          } else {
            this.config = loaded
          }
        }
      })().catch((err) => {
        this.initPromise = null
        throw err
      })
    }
    await this.initPromise
    if (this.config?.activePath && !existsSync(this.config.activePath)) {
      this.config.activePath = null
    }
    return this.snapshotState()
  }

  private async loadConfig(): Promise<WorkspaceConfigFile> {
    if (!existsSync(this.configPath)) {
      return { activePath: null, recentPaths: [] }
    }
    try {
      const parsed = JSON.parse(await fs.readFile(this.configPath, 'utf8')) as Partial<WorkspaceConfigFile>
      const activePath = typeof parsed.activePath === 'string' && parsed.activePath ? path.resolve(parsed.activePath) : null
      const recentPaths = Array.isArray(parsed.recentPaths)
        ? parsed.recentPaths.filter((p): p is string => typeof p === 'string' && p.length > 0).map((p) => path.resolve(p))
        : []
      return { activePath, recentPaths }
    } catch {
      return { activePath: null, recentPaths: [] }
    }
  }

  private enqueueWrite(absPath: string, task: () => Promise<void>): Promise<void> {
    const key = process.platform === 'win32' ? absPath.toLowerCase() : absPath
    const prev = this.writeQueues.get(key) ?? Promise.resolve()
    const next = prev.then(task, task)
    const settled = next.then(
      () => {
        if (this.writeQueues.get(key) === settled) this.writeQueues.delete(key)
      },
      () => {
        if (this.writeQueues.get(key) === settled) this.writeQueues.delete(key)
      },
    )
    this.writeQueues.set(key, settled)
    return next
  }

  private async saveConfig(): Promise<void> {
    if (!this.config) return
    const payload = `${JSON.stringify(this.config, null, 2)}\n`
    await this.enqueueWrite(this.configPath, () => writeFileAtomic(this.configPath, payload))
  }

  private snapshotState(): WorkspaceState {
    const cfg = this.config ?? { activePath: null, recentPaths: [] }
    return {
      activePath: cfg.activePath,
      cachePath: this.cacheDir,
      recentPaths: [...cfg.recentPaths],
    }
  }

  async getState(): Promise<WorkspaceState> {
    return this.ensureInitialized()
  }

  getCacheDir(): string {
    return this.cacheDir
  }

  async selectDirectory(dirPath: string): Promise<WorkspaceState> {
    await this.ensureInitialized()
    const resolved = path.resolve(dirPath)
    await fs.mkdir(resolved, { recursive: true })
    const prev = this.config?.recentPaths ?? []
    const nextRecent = [resolved, ...prev.filter((p) => !sameFsPath(p, resolved))].slice(0, 10)
    this.config = { activePath: resolved, recentPaths: nextRecent }
    await this.saveConfig()
    return this.snapshotState()
  }

  async forgetDirectory(dirPath: string): Promise<WorkspaceState> {
    await this.ensureInitialized()
    const resolved = path.resolve(dirPath)
    const prev = this.config ?? { activePath: null, recentPaths: [] }
    const recentPaths = prev.recentPaths.filter((p) => !sameFsPath(p, resolved))
    const activePath =
      prev.activePath && sameFsPath(prev.activePath, resolved)
        ? (recentPaths[0] ?? null)
        : prev.activePath
    this.config = { activePath, recentPaths }
    await this.saveConfig()
    return this.snapshotState()
  }

  private requireActiveRoot(): string {
    const root = this.config?.activePath
    if (!root) {
      throw new Error('No native workspace directory selected')
    }
    return root
  }

  resolveInside(relPath: string): string {
    return resolveRelativeInside(this.requireActiveRoot(), relPath, path)
  }

  async resolvePath(relPath: string): Promise<string> {
    await this.ensureInitialized()
    return this.resolveInside(relPath)
  }

  async readBytes(relPath: string): Promise<Uint8Array> {
    await this.ensureReadyForRead()
    const abs = this.resolveInside(relPath)
    const buf = await fs.readFile(abs)
    this.registerAllowedMedia(abs)
    return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
  }

  async readText(relPath: string, options?: { readonly backupDir?: string }): Promise<string> {
    await this.ensureReadyForRead()
    const abs = this.resolveInside(relPath)
    try {
      const text = await fs.readFile(abs, 'utf8')
      if (options?.backupDir) {
        JSON.parse(text)
      }
      return text
    } catch (primaryErr) {
      if (!options?.backupDir) throw primaryErr
      const backupDirAbs = this.resolveInside(options.backupDir)
      if (!existsSync(backupDirAbs)) throw primaryErr
      const ext = path.extname(abs) || '.json'
      const stem = path.basename(abs, ext)
      const entries = await fs.readdir(backupDirAbs, { withFileTypes: true })
      const backups = entries
        .filter((e) => e.isFile() && e.name.startsWith(`${stem}-`) && e.name.endsWith(ext))
        .map((e) => e.name)
        .sort()
        .reverse()
      for (const name of backups) {
        try {
          const text = await fs.readFile(path.join(backupDirAbs, name), 'utf8')
          JSON.parse(text)
          await writeFileAtomic(abs, text)
          return text
        } catch {
          // Try next older backup.
        }
      }
      throw primaryErr
    }
  }

  async readTextIfExists(
    relPath: string,
    options?: { readonly backupDir?: string },
  ): Promise<string | null> {
    try {
      return await this.readText(relPath, options)
    } catch (err) {
      if ((err as NodeJS.ErrnoException | undefined)?.code === 'ENOENT') {
        return null
      }
      throw err
    }
  }

  async writeBytes(relPath: string, data: Uint8Array, options?: AtomicWriteOptions): Promise<void> {
    if (!this.config?.activePath) {
      await this.ensureInitialized()
    }
    const abs = this.resolveInside(relPath)
    const backupDirAbs = options?.backupDir ? this.resolveInside(options.backupDir) : null
    await this.enqueueWrite(abs, async () => {
      await this.ensureInitialized()
      if (backupDirAbs) {
        await rotateBackup(abs, backupDirAbs, options?.maxBackups ?? DEFAULT_MAX_BACKUPS)
      }
      await writeFileAtomic(abs, data)
    })
  }

  async writeText(relPath: string, text: string, options?: AtomicWriteOptions): Promise<void> {
    if (!this.config?.activePath) {
      await this.ensureInitialized()
    }
    const abs = this.resolveInside(relPath)
    const backupDirAbs = options?.backupDir ? this.resolveInside(options.backupDir) : null
    await this.enqueueWrite(abs, async () => {
      await this.ensureInitialized()
      if (backupDirAbs) {
        await rotateBackup(abs, backupDirAbs, options?.maxBackups ?? DEFAULT_MAX_BACKUPS)
      }
      await writeFileAtomic(abs, text)
    })
  }

  async writeProjectJsonChecked(
    relPath: string,
    text: string,
    options?: CheckedProjectWriteOptions,
    lockedWriter?: LockedProjectJsonWriter | null,
  ): Promise<void> {
    if (!this.config?.activePath) {
      await this.ensureInitialized()
    }
    const abs = this.resolveInside(relPath)
    if (path.extname(abs).toLowerCase() !== '.json') {
      throw new Error(`Checked project write requires a .json target: ${relPath}`)
    }
    const backupDirAbs = options?.backupDir ? this.resolveInside(options.backupDir) : null
    let expectedBaseRevision: number | undefined
    if (options?.expectedBaseRevision !== undefined) {
      if (
        typeof options.expectedBaseRevision !== 'number' ||
        !Number.isFinite(options.expectedBaseRevision) ||
        options.expectedBaseRevision < 0 ||
        options.expectedBaseRevision > 0xffff_ffff
      ) {
        throw new RangeError(
          `Invalid expectedBaseRevision for checked project write: ${String(options.expectedBaseRevision)}`,
        )
      }
      expectedBaseRevision = Math.floor(options.expectedBaseRevision)
    }
    await this.enqueueWrite(abs, async () => {
      await this.ensureInitialized()
      const writer = lockedWriter ?? this.getLockedProjectWriter?.() ?? null
      if (writer) {
        const prevBytes =
          backupDirAbs && existsSync(abs)
            ? await fs.readFile(abs).catch(() => null)
            : null
        await writer(abs, text, expectedBaseRevision)
        if (backupDirAbs && prevBytes) {
          await writeBackupSnapshot(
            abs,
            prevBytes,
            backupDirAbs,
            options?.maxBackups ?? DEFAULT_MAX_BACKUPS,
          )
        }
        return
      }
      if (expectedBaseRevision !== undefined && existsSync(abs)) {
        const existingText = await fs.readFile(abs, 'utf8').catch(() => null)
        if (existingText !== null) {
          const actual = parseJsonRevision(existingText)
          if (actual !== null && actual !== expectedBaseRevision) {
            throw new WorkspaceRevisionConflictError(expectedBaseRevision, actual)
          }
        }
      }
      if (backupDirAbs) {
        await rotateBackup(abs, backupDirAbs, options?.maxBackups ?? DEFAULT_MAX_BACKUPS)
      }
      await writeFileAtomic(abs, text)
    })
  }

  async stat(relPath: string): Promise<WorkspaceEntryStat> {
    await this.ensureReadyForRead()
    const abs = this.resolveInside(relPath)
    try {
      const s = await fs.stat(abs)
      return {
        exists: true,
        isFile: s.isFile(),
        isDirectory: s.isDirectory(),
        size: s.size,
        mtimeMs: s.mtimeMs,
      }
    } catch {
      return { exists: false, isFile: false, isDirectory: false, size: 0, mtimeMs: 0 }
    }
  }

  async list(relPath: string): Promise<readonly WorkspaceDirEntry[]> {
    await this.ensureReadyForRead()
    const abs = this.resolveInside(relPath)
    try {
      const entries = await fs.readdir(abs, { withFileTypes: true })
      return entries
        .filter((entry) => entry.isFile() || entry.isDirectory())
        .map((entry) => ({
          name: entry.name,
          kind: entry.isDirectory() ? 'directory' : 'file',
        }))
    } catch {
      return []
    }
  }

  async ensureDir(relPath: string): Promise<void> {
    await this.ensureInitialized()
    await fs.mkdir(this.resolveInside(relPath), { recursive: true })
  }

  async remove(relPath: string, options?: { readonly recursive?: boolean }): Promise<void> {
    await this.ensureInitialized()
    const abs = this.resolveInside(relPath)
    const root = this.requireActiveRoot()
    if (sameFsPath(abs, root)) {
      throw new Error('Cannot remove workspace root directory')
    }
    await retryOnBusy(() => fs.rm(abs, { recursive: options?.recursive ?? false, force: true }))
  }

  async statPaths(paths: readonly string[]): Promise<Record<string, NativeFileInfo | null>> {
    const out: Record<string, NativeFileInfo | null> = {}
    await Promise.all(
      paths.map(async (rawPath) => {
        const resolved = path.resolve(rawPath)
        try {
          const s = await fs.stat(resolved)
          if (!s.isFile()) {
            out[rawPath] = null
            return
          }
          this.registerAllowedMedia(resolved)
          out[rawPath] = {
            path: resolved,
            name: path.basename(resolved),
            size: s.size,
            mtimeMs: s.mtimeMs,
          }
        } catch {
          out[rawPath] = null
        }
      }),
    )
    return out
  }

  async scanFolderForMedia(
    dirPath: string,
    fileNames: readonly string[],
  ): Promise<Record<string, NativeFileInfo>> {
    const wanted = new Map<string, string>()
    for (const name of fileNames) {
      wanted.set(name.toLowerCase(), name)
    }
    const found: Record<string, NativeFileInfo> = {}
    if (wanted.size === 0) return found

    const queue: Array<{ dir: string; depth: number }> = [{ dir: path.resolve(dirPath), depth: 0 }]
    while (queue.length > 0 && Object.keys(found).length < wanted.size) {
      const next = queue.shift()!
      let entries
      try {
        entries = await fs.readdir(next.dir, { withFileTypes: true })
      } catch {
        continue
      }
      for (const entry of entries) {
        if (entry.name.startsWith('.') || SKIP_SCAN_DIRS.has(entry.name)) continue
        const full = path.join(next.dir, entry.name)
        if (entry.isDirectory()) {
          if (next.depth < MAX_SCAN_DEPTH) {
            queue.push({ dir: full, depth: next.depth + 1 })
          }
          continue
        }
        if (!entry.isFile()) continue
        const matchedName = wanted.get(entry.name.toLowerCase())
        if (!matchedName || found[matchedName]) continue
        try {
          const s = await fs.stat(full)
          if (!s.isFile()) continue
          this.registerAllowedMedia(full)
          found[matchedName] = {
            path: full,
            name: entry.name,
            size: s.size,
            mtimeMs: s.mtimeMs,
          }
        } catch {
          // Ignore unreadable entries.
        }
      }
    }
    return found
  }

  registerAllowedMedia(absPath: string): string {
    const resolved = path.resolve(absPath)
    const token = createHash('sha256').update(resolved).digest('base64url').slice(0, 24)
    this.mediaRegistry.set(token, resolved)
    this.allowedMediaPaths.add(resolved)
    return token
  }

  mediaUrlForPath(absPath: string): string {
    const token = this.registerAllowedMedia(absPath)
    return `${this.scheme}://app/__native_media/${token}`
  }

  resolveMediaToken(token: string): string | null {
    return this.mediaRegistry.get(token) ?? null
  }
}

export function serveNativeMedia(
  request: Request,
  absPath: string | null,
  isolationHeaders: Record<string, string>,
): Response {
  if (!absPath || !existsSync(absPath)) {
    return new Response('Media not found', { status: 404, headers: isolationHeaders })
  }
  const s = statSync(absPath)
  if (!s.isFile()) {
    return new Response('Media not found', { status: 404, headers: isolationHeaders })
  }
  const contentType = STREAM_MIME_TYPES[path.extname(absPath).toLowerCase()] ?? 'application/octet-stream'
  const total = s.size
  const rangeHeader = request.headers.get('range')
  if (rangeHeader) {
    const m = /^bytes=(\d*)-(\d*)$/i.exec(rangeHeader.trim())
    if (!m) {
      return new Response('Invalid range', {
        status: 416,
        headers: { ...isolationHeaders, 'Content-Range': `bytes */${total}` },
      })
    }
    let start = m[1] ? Number.parseInt(m[1], 10) : 0
    let end = m[2] ? Number.parseInt(m[2], 10) : total - 1
    if (!m[1] && m[2]) {
      const suffix = Number.parseInt(m[2], 10)
      start = Math.max(0, total - suffix)
      end = total - 1
    }
    if (start >= total || start > end || end >= total) {
      return new Response('Range not satisfiable', {
        status: 416,
        headers: { ...isolationHeaders, 'Content-Range': `bytes */${total}` },
      })
    }
    const len = end - start + 1
    const body = Readable.toWeb(createReadStream(absPath, { start, end })) as unknown as ReadableStream<Uint8Array>
    return new Response(body, {
      status: 206,
      headers: {
        ...isolationHeaders,
        'Content-Type': contentType,
        'Accept-Ranges': 'bytes',
        'Content-Range': `bytes ${start}-${end}/${total}`,
        'Content-Length': String(len),
      },
    })
  }
  const body = Readable.toWeb(createReadStream(absPath)) as unknown as ReadableStream<Uint8Array>
  return new Response(body, {
    status: 200,
    headers: {
      ...isolationHeaders,
      'Content-Type': contentType,
      'Accept-Ranges': 'bytes',
      'Content-Length': String(total),
    },
  })
}
