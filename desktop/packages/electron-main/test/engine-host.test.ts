import { EventEmitter } from 'node:events'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

type MockChild = EventEmitter & {
  pid: number
  stderr: EventEmitter
  posted: Array<Record<string, unknown>>
  killed: boolean
  postMessage: (msg: Record<string, unknown>) => void
  kill: () => void
  emitReady: (pid?: number) => void
  emitMessage: (msg: Record<string, unknown>) => void
  emitExit: (code: number) => void
}

const forkedChildren: MockChild[] = []
let forkBehavior: ((child: MockChild, index: number) => void) | null = null
let sendFrameMock = vi.fn<
  (
    target: unknown,
    frame: Record<string, unknown>,
    released: () => void,
  ) => Promise<void>
>()
let surfaceTableShouldThrow = false

function createMockChild(pid: number): MockChild {
  const child = new EventEmitter() as MockChild
  child.pid = pid
  child.stderr = new EventEmitter()
  child.posted = []
  child.killed = false
  child.postMessage = (msg: Record<string, unknown>) => {
    child.posted.push(msg)
  }
  child.kill = () => {
    child.killed = true
  }
  child.emitReady = (readyPid = pid) => {
    child.emit('message', { type: 'ready', pid: readyPid })
  }
  child.emitMessage = (msg: Record<string, unknown>) => {
    child.emit('message', msg)
  }
  child.emitExit = (code: number) => {
    child.emit('exit', code)
  }
  return child
}

vi.mock('electron', () => ({
  utilityProcess: {
    fork: vi.fn(() => {
      const idx = forkedChildren.length
      const child = createMockChild(1000 + idx)
      forkedChildren.push(child)
      forkBehavior?.(child, idx)
      return child
    }),
  },
}))

vi.mock('node:module', () => ({
  createRequire: () => () => ({
    SurfaceTable: class MockSurfaceTable {
      cleared = false
      constructor(_surfaceIds: number[], _ownerPid?: number) {
        if (surfaceTableShouldThrow) {
          throw new Error('SurfaceTable creation failed')
        }
      }
      handleFor(slot: number): Buffer {
        return Buffer.from([slot])
      }
      clear(): void {
        this.cleared = true
      }
    },
  }),
}))

vi.mock('../src/frames', () => ({
  sendEngineFrame: (
    target: unknown,
    frame: Record<string, unknown>,
    released: () => void,
  ) => sendFrameMock(target, frame, released),
}))

import {
  EngineHost,
  ensureWindowsAddonRuntimeEnv,
  type EngineOpenParams,
} from '../src/engine-host'

const baseOpenParams = (overrides: Partial<EngineOpenParams> = {}): EngineOpenParams => ({
  project: JSON.stringify({ name: 'test', timeline: { tracks: [], items: [] } }),
  revision: 1,
  media: { m1: '/tmp/a.mp4' },
  ring: 4,
  playerWidth: 640,
  playerHeight: 360,
  devicePixelRatio: 1,
  ...overrides,
})

const mockInfo = {
  frames: 120,
  width: 640,
  height: 360,
  rateNum: 30,
  rateDen: 1,
  ring: 4,
  pixelFormat: 'bgra' as const,
  adapter: 'mock',
  surfaceIds: [1, 2, 3, 4],
  scopeSurfaceIds: [10, 11],
}

function autoRespondOpen(child: MockChild, openGen = 1): void {
  const origPost = child.postMessage.bind(child)
  child.postMessage = (msg: Record<string, unknown>) => {
    origPost(msg)
    if (msg.type === 'open') {
      queueMicrotask(() => {
        child.emitMessage({ type: 'opened', id: msg.id, info: mockInfo, openGeneration: openGen })
      })
    } else if (msg.type === 'close') {
      queueMicrotask(() => {
        child.emitMessage({
          type: 'closed',
          id: msg.id,
          closedReport: null,
          counts: { threads: 0, decoders: 0, leases: 0 },
        })
      })
    } else if (msg.type === 'audioTelemetry') {
      queueMicrotask(() => {
        child.emitMessage({
          type: 'audioTelemetryResult',
          id: msg.id,
          telemetry: {
            samplePosition: 100,
            timeSeconds: 1,
            frame: 30,
            playing: true,
            peakL: 0.5,
            peakR: 0.5,
            rmsL: 0.2,
            rmsR: 0.2,
            underruns: 0,
            headless: false,
          },
        })
      })
    } else if (msg.type === 'renderProjectFrame') {
      queueMicrotask(() => {
        child.emitMessage({
          type: 'renderProjectFrameResult',
          id: msg.id,
          dataUri: 'data:image/png;base64,AQID',
        })
      })
    }
  }
}

describe('EngineHost', () => {
  beforeEach(() => {
    forkedChildren.length = 0
    forkBehavior = null
    surfaceTableShouldThrow = false
    sendFrameMock = vi.fn(async (_t, _f, released) => {
      released()
    })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('replays lastSnapshot + buffered patches in revision order and tracks lastSeekFrame on play/playSpan across crash recovery', async () => {
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      queueMicrotask(() => child.emitReady(2000 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 10,
      maxRestarts: 2,
    })

    await host.open(baseOpenParams({ revision: 1 }))
    host.documentPatch('{"ops":[{"op":"upsert","in":"items","value":{"id":"a"}}]}', 2, {
      m2: '/tmp/b.mp4',
    })
    host.documentPatch('{"ops":[{"op":"upsert","in":"items","value":{"id":"b"}}]}', 3)
    host.playSpan(77, 120, 1, 1, undefined, 5)

    // Crash worker 0
    forkedChildren[0]!.emitExit(1)

    // During recovery backoff, audioTelemetry returns default without spawning a competing worker
    const duringBackoff = await host.audioTelemetry()
    expect(duringBackoff.playing).toBe(false)
    expect(forkedChildren.length).toBe(1)

    await host.waitRecovery()
    expect(forkedChildren.length).toBe(2)

    const recoveredChild = forkedChildren[1]!
    const openMsg = recoveredChild.posted.find((m) => m.type === 'open')
    expect(openMsg).toBeDefined()
    expect(openMsg?.media).toEqual({ m1: '/tmp/a.mp4', m2: '/tmp/b.mp4' })

    const types = recoveredChild.posted.map((m) => m.type)
    const openIdx = types.indexOf('open')
    const patch2Idx = recoveredChild.posted.findIndex((m) => m.type === 'patch' && m.revision === 2)
    const patch3Idx = recoveredChild.posted.findIndex((m) => m.type === 'patch' && m.revision === 3)
    const seekIdx = recoveredChild.posted.findIndex((m) => m.type === 'seek' && m.frame === 77)
    expect(openIdx).toBeGreaterThanOrEqual(0)
    expect(patch2Idx).toBeGreaterThan(openIdx)
    expect(patch3Idx).toBeGreaterThan(patch2Idx)
    expect(seekIdx).toBeGreaterThan(patch3Idx)

    await host.closeAndShutdown()
  })

  it('gates concurrent request() on recovering backoff and prevents post-maxRestarts audioTelemetry zombie spawns', async () => {
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'probeMedia') {
          queueMicrotask(() => child.emitMessage({ type: 'probeMediaResult', id: msg.id, result: { ok: true } }))
        }
      }
      queueMicrotask(() => child.emitReady(3000 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      restartBackoffMs: 25,
      maxRestarts: 1,
    })

    await host.open(baseOpenParams())
    // Crash #1 triggers recovery with 25ms backoff
    forkedChildren[0]!.emitExit(1)

    // Probe called during backoff waits for recovery instead of spawning a racing worker
    const probePromise = host.probeMedia('/tmp/clip.mp4')
    expect(forkedChildren.length).toBe(1)

    const probeResult = await probePromise
    expect(probeResult).toEqual({ ok: true })
    expect(forkedChildren.length).toBe(2)

    // Crash #2 exceeds maxRestarts=1 -> recovery stops and activeOpenGeneration is 0
    forkedChildren[1]!.emitExit(1)
    const telemetry = await host.audioTelemetry()
    expect(telemetry.frame).toBe(0)
    expect(telemetry.playing).toBe(false)
    expect(forkedChildren.length).toBe(2)

    await host.closeAndShutdown()
  })

  it('times out stalled startup and skips close request in closeAndShutdown if startup never settled', async () => {
    // Worker never emits ready
    forkBehavior = () => {}

    const host1 = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      startupTimeoutMs: 30,
    })
    await expect(host1.open(baseOpenParams())).rejects.toThrow(/timed out starting up/)
    expect(forkedChildren[0]!.killed).toBe(true)
    await host1.closeAndShutdown()

    // Now test closeAndShutdown while startup is still hanging
    const host2 = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      startupTimeoutMs: 10_000,
    })
    const pendingOpen = host2.open(baseOpenParams())
    await new Promise((r) => setTimeout(r, 10))
    const counts = await host2.closeAndShutdown()
    expect(counts).toEqual({ threads: 0, decoders: 0, leases: 0 })
    expect(forkedChildren[1]!.posted.some((m) => m.type === 'close')).toBe(false)
    expect(forkedChildren[1]!.killed).toBe(true)
    await expect(pendingOpen).rejects.toThrow(/shutting down/)
  })

  it('queues documentPatch arriving while initial open is spawning/opening and coalesces concurrent opens', async () => {
    let releaseOpen: (() => void) | null = null
    forkBehavior = (child) => {
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'open') {
          if (!releaseOpen) {
            releaseOpen = () => {
              child.emitMessage({ type: 'opened', id: msg.id, info: mockInfo, openGeneration: 1 })
            }
          } else {
            queueMicrotask(() => {
              child.emitMessage({ type: 'opened', id: msg.id, info: mockInfo, openGeneration: 2 })
            })
          }
        } else if (msg.type === 'close') {
          queueMicrotask(() => {
            child.emitMessage({
              type: 'closed',
              id: msg.id,
              closedReport: null,
              counts: { threads: 0, decoders: 0, leases: 0 },
            })
          })
        }
      }
      queueMicrotask(() => child.emitReady(4000))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
    })

    const open1 = host.open(baseOpenParams({ revision: 1 }))
    // Arrives before open1 finishes spawning/opening
    host.documentPatch('{"ops":[{"op":"upsert","in":"items","value":{"id":"early"}}]}', 2)

    await new Promise((r) => setTimeout(r, 10))
    // Patch must NOT have been posted before open1 completed!
    expect(forkedChildren[0]!.posted.some((m) => m.type === 'patch')).toBe(false)

    releaseOpen!()
    await open1

    const types = forkedChildren[0]!.posted.map((m) => m.type)
    expect(types).toEqual(['open', 'cacheStatus', 'patch'])

    // Now test coalescing two concurrent opens while a third is in flight
    releaseOpen = null
    const oA = host.open(baseOpenParams({ playerWidth: 400, revision: 10 }))
    const oB = host.open(baseOpenParams({ playerWidth: 500, revision: 11 }))
    const oC = host.open(baseOpenParams({ playerWidth: 600, revision: 12 }))
    await new Promise((r) => setTimeout(r, 10))
    releaseOpen!()
    await Promise.all([oA, oB, oC])

    const openWidths = forkedChildren[0]!.posted
      .filter((m) => m.type === 'open')
      .map((m) => m.playerWidth)
    // Initial open (640), oA (400), and coalesced oC (600) — oB (500) skipped!
    expect(openWidths).toEqual([640, 400, 600])

    await host.closeAndShutdown()
  })

  it('closes worker playback if SurfaceTableCtor fails after openProject', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(5000))
    }
    surfaceTableShouldThrow = true

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
    })

    await expect(host.open(baseOpenParams())).rejects.toThrow(/SurfaceTable creation failed/)
    expect(forkedChildren[0]!.posted.some((m) => m.type === 'close')).toBe(true)
    const telemetry = await host.audioTelemetry()
    expect(telemetry.playing).toBe(false)

    await host.closeAndShutdown()
  })

  it('guards double release on sendEngineFrame failure, releases dropped stale frames, and skips spawn in cancelProxy', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(6000))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
    })

    // cancelProxy when child is null must not spawn a worker
    await host.cancelProxy('media-1')
    expect(forkedChildren.length).toBe(0)

    await host.open(baseOpenParams())
    const child = forkedChildren[0]!

    // 1. Stale frame (request 2 < lastRequest 5): dropped without sendEngineFrame, but release IS posted
    host.seek(10, 5)
    child.emitMessage({
      type: 'frame',
      openGeneration: 1,
      n: 1,
      tick: 0,
      revision: 1,
      request: 2,
      slot: 0,
      generation: 1,
    })
    expect(sendFrameMock).not.toHaveBeenCalled()
    expect(child.posted.filter((m) => m.type === 'release')).toHaveLength(1)

    // 2. sendEngineFrame calls released() (via imported.release in finally) AND rejects -> must only release ONCE
    sendFrameMock.mockImplementationOnce(async (_t, _f, released) => {
      released()
      throw new Error('sendSharedTexture failed')
    })
    child.emitMessage({
      type: 'frame',
      openGeneration: 1,
      n: 10,
      tick: 0,
      revision: 1,
      request: 5,
      slot: 1,
      generation: 2,
    })
    await new Promise((r) => setTimeout(r, 10))
    const slot1Releases = child.posted.filter((m) => m.type === 'release' && m.slot === 1)
    expect(slot1Releases).toHaveLength(1)

    // 3. Same for scopeFrame: released() + reject -> only one releaseScope
    sendFrameMock.mockImplementationOnce(async (_t, _f, released) => {
      released()
      throw new Error('scope send failed')
    })
    child.emitMessage({
      type: 'scopeFrame',
      openGeneration: 1,
      mode: 'parade',
      slot: 3,
      generation: 4,
    })
    await new Promise((r) => setTimeout(r, 10))
    const scopeReleases = child.posted.filter((m) => m.type === 'releaseScope' && m.slot === 3)
    expect(scopeReleases).toHaveLength(1)

    // 4. renderProjectFrame returns data URI from worker
    const dataUri = await host.renderProjectFrame('{"timeline":{}}', 12, { m1: '/tmp/a.mp4' })
    expect(dataUri).toBe('data:image/png;base64,AQID')

    await host.closeAndShutdown()
  })

  it('cleans up timer and rejects cleanly when postMessage throws in request()', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(7000))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
    })
    await host.open(baseOpenParams())
    forkedChildren[0]!.postMessage = () => {
      throw new Error('channel closed')
    }

    await expect(host.probeMedia('/tmp/a.mp4')).rejects.toThrow(/channel closed/)
    await host.closeAndShutdown()
  })

  it('prepends Windows DLL dirs to PATH before addon load and leaves macOS untouched', () => {
    const appDir = 'C:\\Apps\\DroneClean Studio'
    const binDir = `${appDir}\\resources\\app\\bin`
    const addonPath = `${appDir}\\resources\\app\\dist\\droneclean.node`
    const existing = new Set([
      `${appDir}\\avcodec-63.dll`,
      `${appDir}\\dxcompiler.dll`,
      `${binDir}\\avcodec-63.dll`,
      `${binDir}\\dxcompiler.dll`,
    ])

    const winEnv: NodeJS.ProcessEnv = { Path: 'C:\\Windows\\System32' }
    ensureWindowsAddonRuntimeEnv(addonPath, {
      platform: 'win32',
      execPath: `${appDir}\\DroneClean Studio.exe`,
      env: winEnv,
      existsSync: (p) => existing.has(p),
    })
    expect(winEnv.Path).toBe(`${appDir};${binDir};C:\\Windows\\System32`)
    expect(winEnv.EDITOR_FFMPEG_LIBDIR).toBe(appDir)
    expect(winEnv.EDITOR_DXC_DLL).toBe(`${appDir}\\dxcompiler.dll`)

    // Idempotent second call avoids duplicating runtime dirs on PATH.
    ensureWindowsAddonRuntimeEnv(addonPath, {
      platform: 'win32',
      execPath: `${appDir}\\DroneClean Studio.exe`,
      env: winEnv,
      existsSync: (p) => existing.has(p),
    })
    expect(winEnv.Path).toBe(`${appDir};${binDir};C:\\Windows\\System32`)

    const macEnv: NodeJS.ProcessEnv = { PATH: '/usr/bin' }
    ensureWindowsAddonRuntimeEnv('/Applications/DroneClean Studio.app/Contents/Resources/app/dist/droneclean.node', {
      platform: 'darwin',
      execPath: '/Applications/DroneClean Studio.app/Contents/MacOS/DroneClean Studio',
      env: macEnv,
      existsSync: () => true,
    })
    expect(macEnv).toEqual({ PATH: '/usr/bin' })
  })
})
