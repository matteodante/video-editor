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
})
