import { closeSync, existsSync, mkdirSync, openSync, renameSync, statSync, writeSync } from 'node:fs'
import path from 'node:path'

export type LiveLogSource = 'main' | 'engine' | 'worker' | 'rust' | 'preload' | 'renderer' | 'presenter'
export type LiveLogLevel = 'info' | 'warn' | 'error'

export interface LiveLogOptions {
  readonly dir: string
  readonly maxBytes?: number
  readonly disabled?: boolean
}

const DEFAULT_MAX_BYTES = 25 * 1024 * 1024

export class LiveLog {
  readonly filePath: string
  readonly prevPath: string
  private readonly maxBytes: number
  private readonly disabled: boolean
  private fd: number | null = null
  private bytesWritten = 0

  constructor(options: LiveLogOptions) {
    this.filePath = path.join(options.dir, 'live.jsonl')
    this.prevPath = path.join(options.dir, 'live-prev.jsonl')
    this.maxBytes = Math.max(1024, options.maxBytes ?? DEFAULT_MAX_BYTES)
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
    if (this.disabled || this.fd === null) return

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

    try {
      const written = writeSync(this.fd, line)
      this.bytesWritten += written
      if (this.bytesWritten > this.maxBytes) {
        this.rotate()
      }
    } catch {}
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
    if (this.fd === null) return
    try {
      closeSync(this.fd)
    } catch {}
    this.fd = null
  }
}
