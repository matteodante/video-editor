import {
  renameSync,
  unlinkSync,
  watch as fsWatch,
  writeFileSync,
  type FSWatcher,
  type Stats,
} from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import type { WorkspaceProjectChangeEvent } from '@editor/host-bridge'

const PROJECT_JSON_FILENAME = 'project.json'
export const PROJECT_OPEN_MARKER_FILENAME = '.project-open.json'
const DEFAULT_DEBOUNCE_MS = 250
const DEFAULT_EVENT_CHANNEL = 'editor:workspace:projectChanged'
const DEFAULT_RESET_EVENT_CHANNEL = 'editor:workspace:projectWatchersReset'
const DEFAULT_STAT_RETRY_DELAYS_MS = [50, 100, 150] as const

export type ProjectWatcherStatFn = (
  filePath: string,
) => Promise<Pick<Stats, 'isFile' | 'mtimeMs' | 'ctimeMs' | 'size' | 'ino'>>

export interface ProjectWatcherSender {
  readonly id: number
  isDestroyed(): boolean
  send(channel: string, ...args: unknown[]): void
  on?(event: string, listener: (...args: unknown[]) => void): unknown
  once?(event: string, listener: (...args: unknown[]) => void): unknown
}

export interface ProjectWatcherManagerOptions {
  readonly resolveProjectDir: (projectId: string) => Promise<string>
  readonly eventChannel?: string
  readonly resetEventChannel?: string
  readonly debounceMs?: number
  readonly onError?: (projectId: string, error: unknown) => void
  readonly statFile?: ProjectWatcherStatFn
  readonly statRetryDelaysMs?: readonly number[]
}

interface WatchEntry {
  readonly projectId: string
  readonly dirAbs: string
  readonly projectJsonAbs: string
  readonly sender: ProjectWatcherSender
  readonly watcher: FSWatcher
  timer: ReturnType<typeof setTimeout> | null
  lastStatFingerprint: string | null
  closed: boolean
}

export function assertValidProjectId(projectId: string): string {
  if (typeof projectId !== 'string') {
    throw new Error('Project ID must be a string')
  }
  const trimmed = projectId.trim()
  if (
    trimmed.length === 0 ||
    trimmed === '.' ||
    trimmed === '..' ||
    trimmed.includes('\0') ||
    trimmed.includes('/') ||
    trimmed.includes('\\')
  ) {
    throw new Error(`Invalid project ID for watch: ${projectId}`)
  }
  return trimmed
}

function classifyWatchedFilename(filename: string | Buffer | null): 'match' | 'ambiguous' | 'ignore' {
  if (filename === null) return 'ambiguous'
  const raw = Buffer.isBuffer(filename) ? filename.toString('utf8') : filename
  if (!raw) return 'ambiguous'
  const parts = raw.split(/[/\\]/)
  const base = parts[parts.length - 1] ?? ''
  return base.toLowerCase() === PROJECT_JSON_FILENAME ? 'match' : 'ignore'
}

function isTransientStatError(error: unknown): boolean {
  const code = (error as NodeJS.ErrnoException | undefined)?.code
  return code === 'EBUSY' || code === 'EPERM' || code === 'ENOENT'
}

interface FileStatSummary {
  readonly mtimeMs: number
  readonly size: number
  readonly fingerprint: string
}

async function readFileStat(
  filePath: string,
  statFile: ProjectWatcherStatFn,
  retryDelaysMs: readonly number[] = [],
  shouldAbort?: () => boolean,
): Promise<FileStatSummary | null> {
  for (let attempt = 0; attempt <= retryDelaysMs.length; attempt++) {
    if (shouldAbort?.()) return null
    try {
      const s = await statFile(filePath)
      if (!s.isFile()) return null
      return {
        mtimeMs: s.mtimeMs,
        size: s.size,
        fingerprint: `${s.ino}:${s.mtimeMs}:${s.ctimeMs}:${s.size}`,
      }
    } catch (error) {
      if (attempt < retryDelaysMs.length && isTransientStatError(error)) {
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, retryDelaysMs[attempt]!)
          timer.unref?.()
        })
        continue
      }
      return null
    }
  }
  return null
}

export class ProjectWatcherManager {
  private readonly resolveProjectDir: (projectId: string) => Promise<string>
  private readonly eventChannel: string
  private readonly resetEventChannel: string
  private readonly debounceMs: number
  private readonly onError?: (projectId: string, error: unknown) => void
  private readonly statFile: ProjectWatcherStatFn
  private readonly statRetryDelaysMs: readonly number[]
  private readonly watchersBySender = new Map<number, Map<string, WatchEntry>>()
  private readonly generationByKey = new Map<string, number>()
  private readonly sendersById = new Map<number, ProjectWatcherSender>()
  private nextGeneration = 0
  private disposed = false

  constructor(options: ProjectWatcherManagerOptions) {
    this.resolveProjectDir = options.resolveProjectDir
    this.eventChannel = options.eventChannel ?? DEFAULT_EVENT_CHANNEL
    this.resetEventChannel = options.resetEventChannel ?? DEFAULT_RESET_EVENT_CHANNEL
    this.debounceMs = Math.max(0, options.debounceMs ?? DEFAULT_DEBOUNCE_MS)
    this.onError = options.onError
    this.statFile = options.statFile ?? ((filePath) => fs.stat(filePath))
    this.statRetryDelaysMs = options.statRetryDelaysMs ?? DEFAULT_STAT_RETRY_DELAYS_MS
  }

  get activeWatchCount(): number {
    let total = 0
    for (const senderMap of this.watchersBySender.values()) {
      total += senderMap.size
    }
    return total
  }

  get trackedGenerationCount(): number {
    return this.generationByKey.size
  }

  private watchKey(senderId: number, projectId: string): string {
    return `${senderId}:${projectId}`
  }

  private bumpGeneration(senderId: number, projectId: string): number {
    const key = this.watchKey(senderId, projectId)
    this.nextGeneration += 1
    this.generationByKey.set(key, this.nextGeneration)
    return this.nextGeneration
  }

  private clearGenerationIfUnused(senderId: number, projectId: string, gen: number): void {
    const key = this.watchKey(senderId, projectId)
    if (
      this.generationByKey.get(key) === gen &&
      !this.watchersBySender.get(senderId)?.has(projectId)
    ) {
      this.generationByKey.delete(key)
    }
  }

  private attachSenderCleanup(sender: ProjectWatcherSender): void {
    if (this.sendersById.has(sender.id)) return
    this.sendersById.set(sender.id, sender)

    const cleanup = () => {
      this.unwatchSender(sender.id)
    }
    sender.on?.('did-start-navigation', (details: unknown) => {
      const nav = details as { isMainFrame?: boolean; isSameDocument?: boolean } | undefined
      if (nav?.isMainFrame && !nav.isSameDocument) {
        cleanup()
      }
    })
    sender.on?.('render-process-gone', cleanup)
    sender.once?.('destroyed', () => {
      cleanup()
      this.sendersById.delete(sender.id)
    })
  }

  private hasActiveWatchOnDir(dirAbs: string, exclude?: WatchEntry): boolean {
    for (const senderMap of this.watchersBySender.values()) {
      for (const candidate of senderMap.values()) {
        if (candidate !== exclude && !candidate.closed && candidate.dirAbs === dirAbs) {
          return true
        }
      }
    }
    return false
  }

  private writeOpenMarker(dirAbs: string, projectId: string): void {
    const markerPath = path.join(dirAbs, PROJECT_OPEN_MARKER_FILENAME)
    const tmpPath = `${markerPath}.${process.pid}.tmp`
    const body = JSON.stringify({ pid: process.pid, projectId, openedAt: Date.now() })
    try {
      writeFileSync(tmpPath, body, 'utf8')
      renameSync(tmpPath, markerPath)
    } catch {
      try {
        unlinkSync(tmpPath)
      } catch {}
      try {
        writeFileSync(markerPath, body, 'utf8')
      } catch {}
    }
  }

  private removeOpenMarkerIfUnused(entry: WatchEntry): void {
    if (this.hasActiveWatchOnDir(entry.dirAbs, entry)) return
    try {
      unlinkSync(path.join(entry.dirAbs, PROJECT_OPEN_MARKER_FILENAME))
    } catch {}
  }

  private closeEntry(entry: WatchEntry): void {
    if (entry.closed) return
    entry.closed = true
    if (entry.timer !== null) {
      clearTimeout(entry.timer)
      entry.timer = null
    }
    try {
      entry.watcher.close()
    } catch {}
    this.removeOpenMarkerIfUnused(entry)
  }

  async watch(sender: ProjectWatcherSender, rawProjectId: string): Promise<boolean> {
    if (this.disposed || sender.isDestroyed()) return false
    const projectId = assertValidProjectId(rawProjectId)
    this.attachSenderCleanup(sender)

    const key = this.watchKey(sender.id, projectId)
    const gen = this.bumpGeneration(sender.id, projectId)
    let dirAbs: string
    try {
      dirAbs = path.resolve(await this.resolveProjectDir(projectId))
    } catch (err) {
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      throw err
    }
    if (this.disposed || sender.isDestroyed() || this.generationByKey.get(key) !== gen) {
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      return false
    }

    const existing = this.watchersBySender.get(sender.id)?.get(projectId)
    if (existing && !existing.closed && existing.dirAbs === dirAbs) {
      return true
    }
    if (existing) {
      this.closeEntry(existing)
      this.watchersBySender.get(sender.id)?.delete(projectId)
    }

    try {
      const dirStat = await fs.stat(dirAbs)
      if (!dirStat.isDirectory()) {
        this.clearGenerationIfUnused(sender.id, projectId, gen)
        return false
      }
    } catch {
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      return false
    }

    if (this.disposed || sender.isDestroyed() || this.generationByKey.get(key) !== gen) {
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      return false
    }

    const projectJsonAbs = path.join(dirAbs, PROJECT_JSON_FILENAME)
    const initialStat = await readFileStat(projectJsonAbs, this.statFile)

    if (this.disposed || sender.isDestroyed() || this.generationByKey.get(key) !== gen) {
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      return false
    }

    let watcher: FSWatcher
    try {
      watcher = fsWatch(dirAbs, { persistent: false })
    } catch (err) {
      this.onError?.(projectId, err)
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      return false
    }

    const entry: WatchEntry = {
      projectId,
      dirAbs,
      projectJsonAbs,
      sender,
      watcher,
      timer: null,
      lastStatFingerprint: initialStat?.fingerprint ?? null,
      closed: false,
    }

    const flush = async () => {
      if (entry.closed || this.disposed) return

      if (entry.sender.isDestroyed()) {
        this.unwatchSender(entry.sender.id)
        return
      }
      const nextStat = await readFileStat(
        entry.projectJsonAbs,
        this.statFile,
        this.statRetryDelaysMs,
        () => entry.closed || this.disposed,
      )
      if (entry.closed || this.disposed || !nextStat) return
      if (nextStat.fingerprint === entry.lastStatFingerprint) return
      entry.lastStatFingerprint = nextStat.fingerprint
      if (entry.sender.isDestroyed()) {
        this.unwatchSender(entry.sender.id)
        return
      }
      const payload: WorkspaceProjectChangeEvent = {
        projectId: entry.projectId,
        mtimeMs: nextStat.mtimeMs,
        size: nextStat.size,
      }
      try {
        entry.sender.send(this.eventChannel, payload)
      } catch (err) {
        this.onError?.(entry.projectId, err)
        this.unwatch(entry.sender.id, entry.projectId)
      }
    }

    watcher.on('change', (_eventType, filename) => {
      if (entry.closed || this.disposed) return
      if (classifyWatchedFilename(filename) === 'ignore') return
      if (entry.timer !== null) {
        clearTimeout(entry.timer)
      }
      entry.timer = setTimeout(() => {
        entry.timer = null
        void flush()
      }, this.debounceMs)
      entry.timer.unref?.()
    })

    watcher.on('error', (err) => {
      this.onError?.(entry.projectId, err)
      this.unwatch(entry.sender.id, entry.projectId)
    })

    let senderMap = this.watchersBySender.get(sender.id)
    if (!senderMap) {
      senderMap = new Map()
      this.watchersBySender.set(sender.id, senderMap)
    }
    senderMap.set(projectId, entry)
    this.writeOpenMarker(dirAbs, projectId)

    await flush()
    if (entry.closed || this.disposed || sender.isDestroyed()) {
      this.closeEntry(entry)
      if (senderMap.get(projectId) === entry) {
        senderMap.delete(projectId)
      }
      this.clearGenerationIfUnused(sender.id, projectId, gen)
      return false
    }
    return true
  }

  unwatch(senderId: number, rawProjectId: string): void {
    let projectId: string
    try {
      projectId = assertValidProjectId(rawProjectId)
    } catch {
      return
    }
    this.generationByKey.delete(this.watchKey(senderId, projectId))
    const senderMap = this.watchersBySender.get(senderId)
    if (!senderMap) return
    const entry = senderMap.get(projectId)
    if (entry) {
      this.closeEntry(entry)
      senderMap.delete(projectId)
    }
    if (senderMap.size === 0) {
      this.watchersBySender.delete(senderId)
    }
  }

  unwatchSender(senderId: number): void {
    const senderMap = this.watchersBySender.get(senderId)
    if (senderMap) {
      for (const entry of senderMap.values()) {
        this.closeEntry(entry)
      }
      senderMap.clear()
      this.watchersBySender.delete(senderId)
    }
    const prefix = `${senderId}:`
    for (const key of [...this.generationByKey.keys()]) {
      if (key.startsWith(prefix)) {
        this.generationByKey.delete(key)
      }
    }
  }

  unwatchAll(): void {
    const sendersToNotify = this.disposed ? [] : [...this.sendersById.values()]
    for (const senderId of [...this.watchersBySender.keys()]) {
      this.unwatchSender(senderId)
    }
    this.generationByKey.clear()
    for (const sender of sendersToNotify) {
      if (sender.isDestroyed()) {
        this.sendersById.delete(sender.id)
        continue
      }
      try {
        sender.send(this.resetEventChannel)
      } catch {}
    }
  }

  dispose(): void {
    this.disposed = true
    this.unwatchAll()
    this.sendersById.clear()
  }
}
