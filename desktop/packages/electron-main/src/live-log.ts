import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  renameSync,
  statSync,
  write as writeAsync,
  writeSync,
} from 'node:fs'
import path from 'node:path'

export type LiveLogSource = 'main' | 'engine' | 'worker' | 'rust' | 'preload' | 'renderer' | 'presenter'
export type LiveLogLevel = 'info' | 'warn' | 'error'

export interface LiveLogOptions {
  readonly dir: string
  readonly maxBytes?: number
  readonly maxQueuedBytes?: number
  readonly disabled?: boolean
  readonly flushIntervalMs?: number
}

const DEFAULT_MAX_BYTES = 25 * 1024 * 1024
const DEFAULT_MAX_QUEUED_BYTES = 4 * 1024 * 1024
const DEFAULT_FLUSH_INTERVAL_MS = 50
const FLUSH_THRESHOLD_BYTES = 16 * 1024
const MAX_CONSECUTIVE_ERRORS = 3
const MAX_BACKOFF_MS = 5000
const FATAL_WRITE_ERROR_CODES = new Set([
  'ENOSPC',
  'EIO',
  'EBADF',
  'EROFS',
  'EDQUOT',
  'EFBIG',
  'EPIPE',
])

interface QueuedEntry {
  readonly line: string
  readonly bytes: number
}

export class LiveLog {
  readonly filePath: string
  readonly prevPath: string
  private readonly maxBytes: number
  private readonly maxQueuedBytes: number
  private readonly flushIntervalMs: number
  private disabled: boolean
  private fd: number | null = null
  private bytesWritten = 0
  private queue: QueuedEntry[] = []
  private queuedBytes = 0
  private droppedCount = 0
  private consecutiveErrors = 0
  private flushTimer: ReturnType<typeof setTimeout> | null = null
  private immediateScheduled = false
  private inFlight = false
  private closing = false
  private closeWaiters: Array<() => void> = []

  constructor(options: LiveLogOptions) {
    this.filePath = path.join(options.dir, 'live.jsonl')
    this.prevPath = path.join(options.dir, 'live-prev.jsonl')
    this.maxBytes = Math.max(1024, options.maxBytes ?? DEFAULT_MAX_BYTES)
    this.maxQueuedBytes = Math.max(1024, options.maxQueuedBytes ?? DEFAULT_MAX_QUEUED_BYTES)
    this.flushIntervalMs = Math.max(1, options.flushIntervalMs ?? DEFAULT_FLUSH_INTERVAL_MS)
    this.disabled = Boolean(options.disabled)

    if (this.disabled) return

    try {
      mkdirSync(options.dir, { recursive: true })
      let openFlags: 'a' | 'w' = 'a'
      if (existsSync(this.filePath)) {
        try {
          if (statSync(this.filePath).size > 0) {
            renameSync(this.filePath, this.prevPath)
          }
        } catch {
          openFlags = 'w'
        }
      }
      this.fd = openSync(this.filePath, openFlags)
    } catch {
      this.fd = null
    }
  }

  write(
    source: LiveLogSource,
    event: string,
    data?: Record<string, unknown>,
    level: LiveLogLevel = 'info',
  ): void {
    if (this.disabled || this.fd === null || this.closing) return

    const record: Record<string, unknown> = {
      ts: new Date().toISOString(),
      ms: Math.round(performance.now()),
      level,
      src: source,
      ev: event,
    }
    if (data && Object.keys(data).length > 0) {
      record.d = data
    }

    let line: string
    try {
      line = `${JSON.stringify(record)}\n`
    } catch {
      line = `${JSON.stringify({
        ts: record.ts,
        ms: record.ms,
        level,
        src: source,
        ev: event,
        d: { serializationError: true },
      })}\n`
    }

    const bytes = Buffer.byteLength(line, 'utf8')
    if (this.queuedBytes + bytes > this.maxQueuedBytes) {
      this.droppedCount += 1
      return
    }
    this.queue.push({ line, bytes })
    this.queuedBytes += bytes

    if (this.inFlight) return
    if (this.consecutiveErrors > 0) {
      this.scheduleBackoffFlush()
      return
    }
    if (this.queuedBytes >= FLUSH_THRESHOLD_BYTES) {
      this.clearFlushTimer()
      if (!this.immediateScheduled) {
        this.immediateScheduled = true
        setImmediate(() => {
          this.immediateScheduled = false
          if (!this.closing) this.pumpAsync()
        })
      }
    } else if (this.flushTimer === null && !this.immediateScheduled) {
      this.flushTimer = setTimeout(() => {
        this.flushTimer = null
        if (!this.closing) this.pumpAsync()
      }, this.flushIntervalMs)
      this.flushTimer.unref?.()
    }
  }

  private clearFlushTimer(): void {
    if (this.flushTimer !== null) {
      clearTimeout(this.flushTimer)
      this.flushTimer = null
    }
  }

  private formatDroppedLine(dropped: number): string {
    return `${JSON.stringify({
      ts: new Date().toISOString(),
      ms: Math.round(performance.now()),
      level: 'warn',
      src: 'main',
      ev: 'log.dropped',
      d: { dropped, maxQueuedBytes: this.maxQueuedBytes },
    })}\n`
  }

  private handleWriteFailure(err?: unknown): void {
    const code = (err as NodeJS.ErrnoException | undefined)?.code
    this.consecutiveErrors += 1
    if (
      (typeof code === 'string' && FATAL_WRITE_ERROR_CODES.has(code)) ||
      this.consecutiveErrors >= MAX_CONSECUTIVE_ERRORS
    ) {
      this.disableAfterFailure()
      return
    }
    if (!this.closing) {
      this.scheduleBackoffFlush()
    }
  }

  private scheduleBackoffFlush(): void {
    if (this.disabled || this.closing || this.fd === null || this.flushTimer !== null) return
    const delayMs = Math.min(
      MAX_BACKOFF_MS,
      this.flushIntervalMs * 2 ** Math.max(0, this.consecutiveErrors - 1),
    )
    this.flushTimer = setTimeout(() => {
      this.flushTimer = null
      if (!this.closing) this.pumpAsync()
    }, delayMs)
    this.flushTimer.unref?.()
  }

  private disableAfterFailure(): void {
    this.disabled = true
    this.clearFlushTimer()
    this.queue = []
    this.queuedBytes = 0
    this.droppedCount = 0
    if (!this.inFlight && this.fd !== null) {
      try {
        closeSync(this.fd)
      } catch {}
      this.fd = null
    }
  }

  /** Takes the longest contiguous prefix of `queue` that stops at the first entry crossing `maxBytes`. */
  private takeNextBatch(): Buffer | null {
    if (this.queue.length === 0) {
      if (this.droppedCount === 0) return null
      const dropped = this.droppedCount
      this.droppedCount = 0
      return Buffer.from(this.formatDroppedLine(dropped), 'utf8')
    }
    if (this.bytesWritten + this.queuedBytes <= this.maxBytes) {
      let text = this.queue.map((e) => e.line).join('')
      this.queue = []
      this.queuedBytes = 0
      if (this.droppedCount > 0) {
        const dropped = this.droppedCount
        this.droppedCount = 0
        text += this.formatDroppedLine(dropped)
      }
      return Buffer.from(text, 'utf8')
    }
    let count = 0
    let batchBytes = 0
    for (let i = 0; i < this.queue.length; i += 1) {
      count += 1
      batchBytes += this.queue[i]!.bytes
      if (this.bytesWritten + batchBytes > this.maxBytes) break
    }
    const taken = this.queue.splice(0, count)
    this.queuedBytes = Math.max(0, this.queuedBytes - batchBytes)
    return Buffer.from(taken.map((e) => e.line).join(''), 'utf8')
  }

  private pumpAsync(): void {
    if (
      this.inFlight ||
      this.disabled ||
      this.fd === null ||
      (this.queue.length === 0 && this.droppedCount === 0)
    ) {
      return
    }
    const fd = this.fd
    const chunk = this.takeNextBatch()
    if (!chunk) return
    this.inFlight = true
    this.writeChunkAsync(fd, chunk, 0)
  }

  private writeChunkAsync(fd: number, chunk: Buffer, offset: number): void {
    const remaining = chunk.length - offset
    writeAsync(fd, chunk, offset, remaining, null, (err, written) => {
      if (err) {
        this.inFlight = false
        this.handleWriteFailure(err)
        if (this.closing) {
          this.drainSyncAndCloseFd()
        }
        return
      }
      const n = typeof written === 'number' ? written : 0
      if (n <= 0) {
        this.inFlight = false
        this.handleWriteFailure()
        if (this.closing) {
          this.drainSyncAndCloseFd()
        }
        return
      }
      this.consecutiveErrors = 0
      this.bytesWritten += n
      const nextOffset = offset + n
      if (nextOffset < chunk.length) {
        this.writeChunkAsync(fd, chunk, nextOffset)
        return
      }
      this.inFlight = false
      if (this.disabled) {
        this.drainSyncAndCloseFd()
        return
      }
      if (this.bytesWritten > this.maxBytes) {
        this.rotate()
      }
      if (this.closing) {
        this.drainSyncAndCloseFd()
        return
      }
      if ((this.queue.length > 0 || this.droppedCount > 0) && this.fd !== null && !this.disabled) {
        this.pumpAsync()
      }
    })
  }

  private writeChunkSync(chunk: Buffer): boolean {
    if (this.fd === null) return false
    let offset = 0
    while (offset < chunk.length && this.fd !== null) {
      try {
        const written = writeSync(this.fd, chunk, offset, chunk.length - offset)
        if (written <= 0) {
          this.handleWriteFailure()
          return false
        }
        this.consecutiveErrors = 0
        this.bytesWritten += written
        offset += written
      } catch (err) {
        this.handleWriteFailure(err)
        return false
      }
    }
    return offset === chunk.length
  }

  private drainSync(allowRotate = true): void {
    if (this.fd === null || this.disabled) {
      this.queue = []
      this.queuedBytes = 0
      this.droppedCount = 0
      return
    }
    while ((this.queue.length > 0 || this.droppedCount > 0) && this.fd !== null && !this.disabled) {
      const chunk = this.takeNextBatch()
      if (!chunk) break
      if (!this.writeChunkSync(chunk)) break
      if (allowRotate && this.bytesWritten > this.maxBytes) {
        this.rotate()
      }
    }
  }

  private drainSyncAndCloseFd(): void {
    this.drainSync(true)
    if (this.fd !== null) {
      try {
        closeSync(this.fd)
      } catch {}
      this.fd = null
    }
    const waiters = this.closeWaiters.splice(0)
    for (const resolve of waiters) resolve()
  }

  private rotate(): void {
    const prevBytes = this.bytesWritten
    try {
      if (this.fd !== null) {
        closeSync(this.fd)
        this.fd = null
      }
      let openFlags: 'a' | 'w' = 'a'
      try {
        renameSync(this.filePath, this.prevPath)
      } catch {
        openFlags = 'w'
      }
      this.fd = openSync(this.filePath, openFlags)
      this.bytesWritten = 0
      const line = `${JSON.stringify({
        ts: new Date().toISOString(),
        ms: Math.round(performance.now()),
        level: 'info',
        src: 'main',
        ev: 'log.rotated',
        d: { prevBytes, maxBytes: this.maxBytes },
      })}\n`
      this.bytesWritten = writeSync(this.fd, line)
    } catch {
      this.fd = null
    }
  }

  close(): void {
    this.closing = true
    this.clearFlushTimer()
    if (this.inFlight) {
      this.drainSync(false)
      return
    }
    this.drainSyncAndCloseFd()
  }

  flushAndClose(): Promise<void> {
    this.closing = true
    this.clearFlushTimer()
    if (!this.inFlight) {
      this.drainSyncAndCloseFd()
      return Promise.resolve()
    }
    return new Promise((resolve) => {
      this.closeWaiters.push(resolve)
    })
  }
}
