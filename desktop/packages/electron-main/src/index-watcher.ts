import { watch as fsWatch, type FSWatcher } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import type { WorkspaceIndexChangeEvent } from '@editor/host-bridge'
import type { ProjectWatcherSender } from './project-watcher'

const INDEX_JSON_FILENAME = 'index.json'
const DEFAULT_DEBOUNCE_MS = 250
const DEFAULT_EVENT_CHANNEL = 'editor:workspace:indexChanged'
const DEFAULT_RESET_EVENT_CHANNEL = 'editor:workspace:indexWatchersReset'
const DEFAULT_READ_RETRY_DELAYS_MS = [50, 100, 150] as const

export interface WorkspaceIndexWatcherOptions {
  readonly resolveWorkspaceDir: () => Promise<string | null>
  readonly eventChannel?: string
  readonly resetEventChannel?: string
  readonly debounceMs?: number
  readonly onError?: (error: unknown) => void
  readonly readRetryDelaysMs?: readonly number[]
}

interface IndexWatchEntry {
  readonly dirAbs: string
  readonly indexJsonAbs: string
  readonly sender: ProjectWatcherSender
  readonly watcher: FSWatcher
  timer: ReturnType<typeof setTimeout> | null
  lastFingerprint: string | null
  closed: boolean
}

interface IndexSnapshot {
  readonly fingerprint: string
  readonly updatedAt: number
  readonly projectCount: number
}

function classifyIndexFilename(filename: string | Buffer | null): 'match' | 'ambiguous' | 'ignore' {
  if (filename === null) return 'ambiguous'
  const raw = Buffer.isBuffer(filename) ? filename.toString('utf8') : filename
  if (!raw) return 'ambiguous'
  const parts = raw.split(/[/\\]/)
  const base = parts[parts.length - 1] ?? ''
  return base.toLowerCase() === INDEX_JSON_FILENAME ? 'match' : 'ignore'
}

function isTransientReadError(error: unknown): boolean {
  const code = (error as NodeJS.ErrnoException | undefined)?.code
  return code === 'EBUSY' || code === 'EPERM' || code === 'ENOENT'
}

function fingerprintIndexText(raw: string): IndexSnapshot {
  try {
    const parsed = JSON.parse(raw) as {
      updatedAt?: unknown
      projects?: Array<{ id?: unknown; name?: unknown; updatedAt?: unknown }>
    }
    if (parsed && Array.isArray(parsed.projects)) {
      const normalized = parsed.projects.map((p) => [
        String(p?.id ?? ''),
        String(p?.name ?? ''),
        Number(p?.updatedAt ?? 0),
      ])
      return {
        fingerprint: JSON.stringify(normalized),
        updatedAt: typeof parsed.updatedAt === 'number' ? parsed.updatedAt : Date.now(),
        projectCount: parsed.projects.length,
      }
    }
  } catch {
    // Non-standard JSON falls back to raw content fingerprint.
  }
  return { fingerprint: `raw:${raw}`, updatedAt: Date.now(), projectCount: 0 }
}

async function readIndexSnapshot(
  filePath: string,
  retryDelaysMs: readonly number[] = [],
  shouldAbort?: () => boolean,
): Promise<IndexSnapshot | null> {
  for (let attempt = 0; attempt <= retryDelaysMs.length; attempt++) {
    if (shouldAbort?.()) return null
    try {
      const raw = await fs.readFile(filePath, 'utf8')
      return fingerprintIndexText(raw)
    } catch (error) {
      if (attempt < retryDelaysMs.length && isTransientReadError(error)) {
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

/** Watches the active workspace's `index.json` while the Projects list is shown. */
export class WorkspaceIndexWatcher {
  private readonly resolveWorkspaceDir: () => Promise<string | null>
  private readonly eventChannel: string
  private readonly resetEventChannel: string
  private readonly debounceMs: number
  private readonly onError?: (error: unknown) => void
  private readonly readRetryDelaysMs: readonly number[]
  private readonly entryBySender = new Map<number, IndexWatchEntry>()
  private readonly generationBySender = new Map<number, number>()
  private readonly sendersById = new Map<number, ProjectWatcherSender>()
  private nextGeneration = 0
  private disposed = false

  constructor(options: WorkspaceIndexWatcherOptions) {
    this.resolveWorkspaceDir = options.resolveWorkspaceDir
    this.eventChannel = options.eventChannel ?? DEFAULT_EVENT_CHANNEL
    this.resetEventChannel = options.resetEventChannel ?? DEFAULT_RESET_EVENT_CHANNEL
    this.debounceMs = Math.max(0, options.debounceMs ?? DEFAULT_DEBOUNCE_MS)
    this.onError = options.onError
    this.readRetryDelaysMs = options.readRetryDelaysMs ?? DEFAULT_READ_RETRY_DELAYS_MS
  }

  get activeWatchCount(): number {
    return this.entryBySender.size
  }

  private bumpGeneration(senderId: number): number {
    this.nextGeneration += 1
    this.generationBySender.set(senderId, this.nextGeneration)
    return this.nextGeneration
  }

  private clearGenerationIfUnused(senderId: number, gen: number): void {
    if (this.generationBySender.get(senderId) === gen && !this.entryBySender.has(senderId)) {
      this.generationBySender.delete(senderId)
    }
  }

  private attachSenderCleanup(sender: ProjectWatcherSender): void {
    if (this.sendersById.has(sender.id)) return
    this.sendersById.set(sender.id, sender)
    const cleanup = () => this.unwatch(sender.id)
    sender.on?.('did-start-navigation', (details: unknown) => {
      const nav = details as { isMainFrame?: boolean; isSameDocument?: boolean } | undefined
      if (nav?.isMainFrame && !nav.isSameDocument) cleanup()
    })
    sender.on?.('render-process-gone', cleanup)
    sender.once?.('destroyed', () => {
      cleanup()
      this.sendersById.delete(sender.id)
    })
  }

  private closeEntry(entry: IndexWatchEntry): void {
    if (entry.closed) return
    entry.closed = true
    if (entry.timer !== null) {
      clearTimeout(entry.timer)
      entry.timer = null
    }
    try {
      entry.watcher.close()
    } catch {}
  }

  async watch(sender: ProjectWatcherSender): Promise<boolean> {
    if (this.disposed || sender.isDestroyed()) return false
    this.attachSenderCleanup(sender)

    const gen = this.bumpGeneration(sender.id)
    let rawDir: string | null
    try {
      rawDir = await this.resolveWorkspaceDir()
    } catch (err) {
      this.clearGenerationIfUnused(sender.id, gen)
      throw err
    }
    if (!rawDir || this.disposed || sender.isDestroyed() || this.generationBySender.get(sender.id) !== gen) {
      this.clearGenerationIfUnused(sender.id, gen)
      return false
    }

    const dirAbs = path.resolve(rawDir)
    const existing = this.entryBySender.get(sender.id)
    if (existing && !existing.closed && existing.dirAbs === dirAbs) {
      return true
    }
    if (existing) {
      this.closeEntry(existing)
      this.entryBySender.delete(sender.id)
    }

    try {
      const dirStat = await fs.stat(dirAbs)
      if (!dirStat.isDirectory()) {
        this.clearGenerationIfUnused(sender.id, gen)
        return false
      }
    } catch {
      this.clearGenerationIfUnused(sender.id, gen)
      return false
    }

    if (this.disposed || sender.isDestroyed() || this.generationBySender.get(sender.id) !== gen) {
      this.clearGenerationIfUnused(sender.id, gen)
      return false
    }

    const indexJsonAbs = path.join(dirAbs, INDEX_JSON_FILENAME)
    const initial = await readIndexSnapshot(indexJsonAbs)
    if (this.disposed || sender.isDestroyed() || this.generationBySender.get(sender.id) !== gen) {
      this.clearGenerationIfUnused(sender.id, gen)
      return false
    }

    let watcher: FSWatcher
    try {
      watcher = fsWatch(dirAbs, { persistent: false })
    } catch (err) {
      this.onError?.(err)
      this.clearGenerationIfUnused(sender.id, gen)
      return false
    }

    const entry: IndexWatchEntry = {
      dirAbs,
      indexJsonAbs,
      sender,
      watcher,
      timer: null,
      lastFingerprint: initial?.fingerprint ?? null,
      closed: false,
    }

    const flush = async () => {
      if (entry.closed || this.disposed) return
      if (entry.sender.isDestroyed()) {
        this.unwatch(entry.sender.id)
        return
      }
      const next = await readIndexSnapshot(
        entry.indexJsonAbs,
        this.readRetryDelaysMs,
        () => entry.closed || this.disposed,
      )
      if (entry.closed || this.disposed) return
      const nextFingerprint = next?.fingerprint ?? null
      if (nextFingerprint === entry.lastFingerprint) return
      entry.lastFingerprint = nextFingerprint
      if (entry.sender.isDestroyed()) {
        this.unwatch(entry.sender.id)
        return
      }
      const payload: WorkspaceIndexChangeEvent = {
        updatedAt: next?.updatedAt ?? Date.now(),
        projectCount: next?.projectCount ?? 0,
      }
      try {
        entry.sender.send(this.eventChannel, payload)
      } catch (err) {
        this.onError?.(err)
        this.unwatch(entry.sender.id)
      }
    }

    watcher.on('change', (_eventType, filename) => {
      if (entry.closed || this.disposed) return
      if (classifyIndexFilename(filename) === 'ignore') return
      if (entry.timer !== null) clearTimeout(entry.timer)
      entry.timer = setTimeout(() => {
        entry.timer = null
        void flush()
      }, this.debounceMs)
      entry.timer.unref?.()
    })

    watcher.on('error', (err) => {
      this.onError?.(err)
      this.unwatch(entry.sender.id)
    })

    this.entryBySender.set(sender.id, entry)
    await flush()
    if (entry.closed || this.disposed || sender.isDestroyed()) {
      this.closeEntry(entry)
      if (this.entryBySender.get(sender.id) === entry) {
        this.entryBySender.delete(sender.id)
      }
      this.clearGenerationIfUnused(sender.id, gen)
      return false
    }
    return true
  }

  unwatch(senderId: number): void {
    this.generationBySender.delete(senderId)
    const entry = this.entryBySender.get(senderId)
    if (entry) {
      this.closeEntry(entry)
      this.entryBySender.delete(senderId)
    }
  }

  unwatchAll(): void {
    const sendersToNotify = this.disposed ? [] : [...this.sendersById.values()]
    for (const senderId of [...this.entryBySender.keys()]) {
      this.unwatch(senderId)
    }
    this.generationBySender.clear()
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
