import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { LiveLog } from '../src/live-log'

const tempDirs: string[] = []

function makeTempDir(): string {
  const dir = mkdtempSync(path.join(os.tmpdir(), 'live-log-test-'))
  tempDirs.push(dir)
  return dir
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!
    rmSync(dir, { recursive: true, force: true })
  }
})

describe('LiveLog', () => {
  it('rotates existing non-empty live.jsonl to live-prev.jsonl on startup', () => {
    const dir = makeTempDir()
    const livePath = path.join(dir, 'live.jsonl')
    const prevPath = path.join(dir, 'live-prev.jsonl')
    writeFileSync(livePath, '{"ev":"old"}\n', 'utf8')

    const log = new LiveLog({ dir })
    log.write('main', 'session.start', { pid: 42 })
    log.close()

    expect(existsSync(prevPath)).toBe(true)
    expect(readFileSync(prevPath, 'utf8')).toBe('{"ev":"old"}\n')
    const lines = readFileSync(livePath, 'utf8').trim().split('\n')
    expect(lines).toHaveLength(1)
    const parsed = JSON.parse(lines[0]!) as Record<string, unknown>
    expect(parsed.ev).toBe('session.start')
    expect(parsed.src).toBe('main')
    expect(parsed.level).toBe('info')
    expect(parsed.d).toEqual({ pid: 42 })
  })

  it('writes valid NDJSON records with optional data and levels', () => {
    const dir = makeTempDir()
    const log = new LiveLog({ dir })
    log.write('renderer', 'console', { message: 'hello' }, 'warn')
    log.write('presenter', 'ready')
    log.close()

    const lines = readFileSync(log.filePath, 'utf8').trim().split('\n')
    expect(lines).toHaveLength(2)

    const first = JSON.parse(lines[0]!) as Record<string, unknown>
    expect(typeof first.ts).toBe('string')
    expect(typeof first.ms).toBe('number')
    expect(first.level).toBe('warn')
    expect(first.src).toBe('renderer')
    expect(first.ev).toBe('console')
    expect(first.d).toEqual({ message: 'hello' })

    const second = JSON.parse(lines[1]!) as Record<string, unknown>
    expect(second.level).toBe('info')
    expect(second.src).toBe('presenter')
    expect(second.ev).toBe('ready')
    expect('d' in second).toBe(false)
  })

  it('rotates live.jsonl to live-prev.jsonl once maxBytes is exceeded', () => {
    const dir = makeTempDir()
    const log = new LiveLog({ dir, maxBytes: 1024 })
    const bigPayload = { chunk: 'x'.repeat(300) }
    for (let i = 0; i < 6; i += 1) {
      log.write('engine', 'tick', { ...bigPayload, i })
    }
    log.write('main', 'after_rotate', { ok: true })
    log.close()

    expect(existsSync(log.prevPath)).toBe(true)
    const prevLines = readFileSync(log.prevPath, 'utf8').trim().split('\n')
    expect(prevLines.length).toBeGreaterThanOrEqual(3)

    const activeLines = readFileSync(log.filePath, 'utf8').trim().split('\n')
    const parsedActive = activeLines.map((line) => JSON.parse(line) as Record<string, unknown>)
    expect(parsedActive.some((r) => r.ev === 'log.rotated')).toBe(true)
    expect(parsedActive[parsedActive.length - 1]?.ev).toBe('after_rotate')
  })

  it('buffers writes asynchronously and preserves every line on flushAndClose()', async () => {
    const dir = makeTempDir()
    const log = new LiveLog({ dir, flushIntervalMs: 5 })
    for (let i = 0; i < 200; i += 1) {
      log.write('engine', 'frame.delivered', { n: i })
    }
    // Wait for async background flush to start/complete, then append more lines and close cleanly.
    await new Promise((r) => setTimeout(r, 25))
    for (let i = 200; i < 250; i += 1) {
      log.write('engine', 'frame.delivered', { n: i })
    }
    await log.flushAndClose()

    const lines = readFileSync(log.filePath, 'utf8').trim().split('\n')
    expect(lines).toHaveLength(250)
    const first = JSON.parse(lines[0]!) as { d?: { n?: number } }
    const last = JSON.parse(lines[249]!) as { d?: { n?: number } }
    expect(first.d?.n).toBe(0)
    expect(last.d?.n).toBe(249)
  })

  it('caps queued bytes under a burst and emits a log.dropped summary record', () => {
    const dir = makeTempDir()
    const log = new LiveLog({ dir, maxQueuedBytes: 1024, flushIntervalMs: 5000 })
    const payload = { blob: 'a'.repeat(120) }
    for (let i = 0; i < 40; i += 1) {
      log.write('engine', 'storm', { ...payload, i })
    }
    log.close()

    const lines = readFileSync(log.filePath, 'utf8').trim().split('\n')
    const parsed = lines.map((line) => JSON.parse(line) as { ev?: string; d?: { dropped?: number } })
    const stormLines = parsed.filter((r) => r.ev === 'storm')
    const droppedLine = parsed.find((r) => r.ev === 'log.dropped')

    expect(stormLines.length).toBeGreaterThan(0)
    expect(stormLines.length).toBeLessThan(15)
    expect(droppedLine).toBeDefined()
    expect(droppedLine?.d?.dropped).toBe(40 - stormLines.length)
  })

  it('synchronously flushes pending async writes on close() before flush timer or immediate fires', () => {
    const dir = makeTempDir()
    const log = new LiveLog({ dir, flushIntervalMs: 10_000 })
    log.write('main', 'pending.one', { seq: 1 })
    log.write('renderer', 'render_process_gone', { reason: 'crashed', exitCode: 11 }, 'error')

    // Writes are still buffered in the async queue prior to close().
    expect(readFileSync(log.filePath, 'utf8')).toBe('')

    log.close()

    // Synchronously flushed to disk with no await needed.
    const lines = readFileSync(log.filePath, 'utf8').trim().split('\n')
    expect(lines).toHaveLength(2)
    expect((JSON.parse(lines[0]!) as { ev?: string }).ev).toBe('pending.one')
    expect((JSON.parse(lines[1]!) as { ev?: string; level?: string }).ev).toBe('render_process_gone')
    expect((JSON.parse(lines[1]!) as { level?: string }).level).toBe('error')
  })

  it('synchronously flushes newly queued crash lines on close() even when an async write is already in flight', async () => {
    const dir = makeTempDir()
    const log = new LiveLog({ dir, flushIntervalMs: 1 })
    const chunk = 'b'.repeat(512)
    for (let i = 0; i < 40; i += 1) {
      log.write('engine', 'burst', { chunk, i })
    }
    // Let setImmediate start the async writeAsync call so inFlight can be active.
    await new Promise<void>((resolve) => setImmediate(resolve))
    log.write('renderer', 'render_process_gone', { reason: 'oom', exitCode: 137 }, 'error')
    log.close()

    // Crash line must already be on disk synchronously before returning from close().
    const immediateContent = readFileSync(log.filePath, 'utf8')
    const immediateParsed = immediateContent
      .trim()
      .split('\n')
      .filter(Boolean)
      .map((line) => JSON.parse(line) as { ev?: string })
    expect(immediateParsed.some((r) => r.ev === 'render_process_gone')).toBe(true)

    // Allow any in-flight callback to settle cleanly before temp dir cleanup.
    await log.flushAndClose()
  })
})
