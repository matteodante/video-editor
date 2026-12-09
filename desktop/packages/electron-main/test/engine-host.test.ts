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

    forkedChildren[0]!.emitExit(1)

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
    forkedChildren[0]!.emitExit(1)

    const probePromise = host.probeMedia('/tmp/clip.mp4')
    expect(forkedChildren.length).toBe(1)

    const probeResult = await probePromise
    expect(probeResult).toEqual({ ok: true })
    expect(forkedChildren.length).toBe(2)

    forkedChildren[1]!.emitExit(1)
    const telemetry = await host.audioTelemetry()
    expect(telemetry.frame).toBe(0)
    expect(telemetry.playing).toBe(false)
    expect(forkedChildren.length).toBe(2)

    await host.closeAndShutdown()
  })

  it('times out stalled startup and skips close request in closeAndShutdown if startup never settled', async () => {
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
    host.documentPatch('{"ops":[{"op":"upsert","in":"items","value":{"id":"early"}}]}', 2)

    await new Promise((r) => setTimeout(r, 10))
    expect(forkedChildren[0]!.posted.some((m) => m.type === 'patch')).toBe(false)

    releaseOpen!()
    await open1

    const types = forkedChildren[0]!.posted.map((m) => m.type)
    expect(types).toEqual(['open', 'cacheStatus', 'patch'])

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

  it('close() closes the open playback and forgets it for recovery; an open asked for after close() wins', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(5000))
    }
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
    })

    await host.open(baseOpenParams())
    const child = forkedChildren[0]!
    await host.close()
    expect(child.posted.filter((m) => m.type === 'close')).toHaveLength(1)
    await host.close()
    expect(child.posted.filter((m) => m.type === 'close')).toHaveLength(1)

    await host.open(baseOpenParams({ revision: 2 }))
    const closing = host.close()
    const reopened = host.open(baseOpenParams({ revision: 3 }))
    await Promise.all([closing, reopened])
    expect(child.posted.filter((m) => m.type === 'close' || m.type === 'open').map((m) => m.type).slice(-2)).toEqual([
      'close',
      'open',
    ])

    const closesBefore = child.posted.filter((m) => m.type === 'close').length
    const opening = host.open(baseOpenParams({ revision: 4 }))
    const waitingClose = host.close()
    const newer = host.open(baseOpenParams({ revision: 5 }))
    await Promise.all([opening, waitingClose, newer])
    expect(child.posted.filter((m) => m.type === 'close')).toHaveLength(closesBefore)
    expect(child.posted.filter((m) => m.type === 'open').at(-1)?.revision).toBe(5)

    await host.closeAndShutdown()
  })

  it('start() brings the worker up before any project, and the first open uses that worker', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(5300))
    }
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
    })

    host.start()
    expect(forkedChildren).toHaveLength(1)
    await host.open(baseOpenParams())
    expect(forkedChildren).toHaveLength(1)
    expect(forkedChildren[0]!.posted.filter((m) => m.type === 'open')).toHaveLength(1)

    await host.closeAndShutdown()
  })

  it('a worker that fails to start from start() is reported, and the first open starts a new one', async () => {
    forkBehavior = (child, idx) => {
      if (idx === 0) {
        queueMicrotask(() => child.emitExit(1))
        return
      }
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(5400))
    }
    const errors: string[] = []
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      onCommandError: (what) => errors.push(what),
    })

    host.start()
    await new Promise((r) => setTimeout(r, 10))
    expect(errors).toEqual(['start'])
    await host.open(baseOpenParams())
    expect(forkedChildren).toHaveLength(2)
    expect(forkedChildren[1]!.posted.filter((m) => m.type === 'open')).toHaveLength(1)

    await host.closeAndShutdown()
  })

  it('a close asked for while a crashed worker waits to restart keeps the project from being reopened', async () => {
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      queueMicrotask(() => child.emitReady(5100 + idx))
    }
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      restartBackoffMs: 10,
    })

    await host.open(baseOpenParams())
    forkedChildren[0]!.emitExit(1)
    await host.close()
    await host.waitRecovery()
    expect(forkedChildren).toHaveLength(2)
    const types = forkedChildren[1]!.posted.map((m) => m.type).filter((t) => t === 'open' || t === 'close')
    expect(types).toEqual([])

    await host.closeAndShutdown()
  })

  it('a close asked for while a recovery reopens the project closes what the recovery opened', async () => {
    const held: { open?: () => void } = {}
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      if (idx === 1) {
        const post = child.postMessage
        child.postMessage = (msg) => {
          if (msg.type === 'open') held.open = () => post(msg)
          else post(msg)
        }
      }
      queueMicrotask(() => child.emitReady(5150 + idx))
    }
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      restartBackoffMs: 10,
    })

    await host.open(baseOpenParams())
    forkedChildren[0]!.emitExit(1)
    await vi.waitFor(() => expect(held.open).toBeDefined())
    const closing = host.close()
    held.open!()
    await closing
    await host.waitRecovery()
    const types = forkedChildren[1]!.posted.map((m) => m.type).filter((t) => t === 'open' || t === 'close')
    expect(types).toEqual(['open', 'close'])

    await host.closeAndShutdown()
  })

  it('a crash during a recovery leaves the newer recovery for a close to wait on', async () => {
    const held: { open?: () => void } = {}
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      if (idx === 2) {
        const post = child.postMessage
        child.postMessage = (msg) => {
          if (msg.type === 'open') held.open = () => post(msg)
          else post(msg)
        }
      }
      if (idx === 1) {
        const post = child.postMessage
        child.postMessage = (msg) => {
          post(msg)
          if (msg.type === 'open') queueMicrotask(() => child.emitExit(1))
        }
      }
      queueMicrotask(() => child.emitReady(5200 + idx))
    }
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      restartBackoffMs: 10,
    })

    await host.open(baseOpenParams())
    forkedChildren[0]!.emitExit(1)
    await vi.waitFor(() => expect(held.open).toBeDefined())
    const closing = host.close()
    held.open!()
    await closing
    await host.waitRecovery()
    const types = forkedChildren[2]!.posted.map((m) => m.type).filter((t) => t === 'open' || t === 'close')
    expect(types).toEqual(['open', 'close'])

    await host.closeAndShutdown()
  })

  it('a worker that fails again soon after its first frame runs out of restarts', async () => {
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      queueMicrotask(() => child.emitReady(5250 + idx))
    }
    const errors: string[] = []
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      restartBackoffMs: 1,
      maxRestarts: 2,
      onCommandError: (what, message) => errors.push(`${what}: ${message}`),
    })

    await host.open(baseOpenParams())
    for (let i = 0; i < 3; i += 1) {
      const child = forkedChildren[i]!
      child.emitMessage({ type: 'frame', openGeneration: i + 1, n: 0, tick: 0, revision: 1, request: 0, slot: 1, generation: 1 })
      child.emitExit(75)
      await host.waitRecovery()
    }
    expect(forkedChildren).toHaveLength(3)
    expect(errors.at(-1)).toMatch(/automatic restart stopped/)

    await host.closeAndShutdown()
  })

  it('a quit before the worker started reports no error', async () => {
    forkBehavior = () => {}
    const errors: string[] = []
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      onCommandError: (what) => errors.push(what),
    })

    host.start()
    await host.closeAndShutdown()
    await new Promise((r) => setTimeout(r, 10))
    expect(errors).toEqual([])
  })

  it('a GPU-process exit gives back the scope pictures Chromium held, as it does the frames', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(5200))
    }
    sendFrameMock = vi.fn(async () => {})
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
    })

    await host.open(baseOpenParams())
    const child = forkedChildren[0]!
    child.emitMessage({ type: 'frame', openGeneration: 1, n: 0, tick: 0, revision: 1, request: 0, slot: 2, generation: 1 })
    child.emitMessage({ type: 'scopeFrame', openGeneration: 1, mode: 'parade', slot: 0, generation: 1 })
    child.emitMessage({ type: 'scopeFrame', openGeneration: 1, mode: 'parade', slot: 1, generation: 2 })
    await new Promise((r) => setTimeout(r, 10))
    expect(child.posted.filter((m) => m.type === 'release' || m.type === 'releaseScope')).toHaveLength(0)

    expect(host.releaseFramesHeldByGpuProcess()).toBe(3)
    expect(child.posted.filter((m) => m.type === 'release').map((m) => m.slot)).toEqual([2])
    expect(child.posted.filter((m) => m.type === 'releaseScope').map((m) => m.slot)).toEqual([0, 1])
    expect(host.releaseFramesHeldByGpuProcess()).toBe(0)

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

    await host.cancelProxy('media-1')
    expect(forkedChildren.length).toBe(0)

    await host.open(baseOpenParams())
    const child = forkedChildren[0]!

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

    const dataUri = await host.renderProjectFrame('{"timeline":{}}', 12, { m1: '/tmp/a.mp4' })
    expect(dataUri).toBe('data:image/png;base64,AQID')

    await host.closeAndShutdown()
  })

  it('sends a replaced worker\'s frame back to nobody, though the new worker counts its opens from 1 again', async () => {
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(4000 + idx))
    }
    const held: Array<() => void> = []
    sendFrameMock = vi.fn(async (_t, _f, released) => {
      held.push(released)
    })
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 10,
      maxRestarts: 2,
    })
    await host.open(baseOpenParams())
    const frame = { type: 'frame', openGeneration: 1, n: 0, tick: 0, revision: 1, request: 1, slot: 0, generation: 1 }
    const scope = { type: 'scopeFrame', openGeneration: 1, mode: 'parade', slot: 0, generation: 1 }
    forkedChildren[0]!.emitMessage(frame)
    forkedChildren[0]!.emitMessage(scope)
    forkedChildren[0]!.emitExit(1)
    await host.waitRecovery()
    const recovered = forkedChildren[1]!
    recovered.emitMessage(frame)
    recovered.emitMessage(scope)
    expect(held).toHaveLength(4)

    held[0]!()
    held[1]!()
    expect(recovered.posted.filter((m) => m.type === 'release' || m.type === 'releaseScope')).toEqual([])
    expect(((await host.collectDiagnostics()).main as { inFlightCount: number }).inFlightCount).toBe(1)
    expect(host.releaseFramesHeldByGpuProcess()).toBe(2)
    expect(((await host.collectDiagnostics()).main as { inFlightCount: number }).inFlightCount).toBe(0)
    expect(recovered.posted.filter((m) => m.type === 'release' || m.type === 'releaseScope')).toEqual([
      { type: 'release', openGeneration: 1, slot: 0, generation: 1 },
      { type: 'releaseScope', openGeneration: 1, slot: 0, generation: 1 },
    ])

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
    const appDir = 'C:\\Apps\\Video Editor'
    const binDir = `${appDir}\\resources\\app\\bin`
    const addonPath = `${appDir}\\resources\\app\\dist\\editor_bridge.node`
    const existing = new Set([
      `${appDir}\\avcodec-63.dll`,
      `${appDir}\\dxcompiler.dll`,
      `${binDir}\\avcodec-63.dll`,
      `${binDir}\\dxcompiler.dll`,
    ])

    const winEnv: NodeJS.ProcessEnv = { Path: 'C:\\Windows\\System32' }
    ensureWindowsAddonRuntimeEnv(addonPath, {
      platform: 'win32',
      execPath: `${appDir}\\Video Editor.exe`,
      env: winEnv,
      existsSync: (p) => existing.has(p),
    })
    expect(winEnv.Path).toBe(`${appDir};${binDir};C:\\Windows\\System32`)
    expect(winEnv.EDITOR_FFMPEG_LIBDIR).toBe(appDir)
    expect(winEnv.EDITOR_DXC_DLL).toBe(`${appDir}\\dxcompiler.dll`)

    ensureWindowsAddonRuntimeEnv(addonPath, {
      platform: 'win32',
      execPath: `${appDir}\\Video Editor.exe`,
      env: winEnv,
      existsSync: (p) => existing.has(p),
    })
    expect(winEnv.Path).toBe(`${appDir};${binDir};C:\\Windows\\System32`)

    const macEnv: NodeJS.ProcessEnv = { PATH: '/usr/bin' }
    ensureWindowsAddonRuntimeEnv('/Applications/Video Editor.app/Contents/Resources/app/dist/editor_bridge.node', {
      platform: 'darwin',
      execPath: '/Applications/Video Editor.app/Contents/MacOS/Video Editor',
      env: macEnv,
      existsSync: () => true,
    })
    expect(macEnv).toEqual({ PATH: '/usr/bin' })
  })

  it('routes typed session commands, undo/redo, journal recovery, and keyed multi-viewport frames', async () => {
    const deltas: unknown[] = []
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'applyCommand') {
          queueMicrotask(() => {
            const delta = {
              revision: 2,
              command: 'moveItem',
              compositionId: null,
              changes: ['items'],
              affectedItemIds: ['clip-0'],
              affectedFrameRanges: [[0, 60]],
            }
            child.emitMessage({ type: 'sessionDelta', openGeneration: 1, delta })
            child.emitMessage({ type: 'applyCommandResult', id: msg.id, delta })
          })
        } else if (msg.type === 'undo') {
          queueMicrotask(() => {
            const delta = {
              revision: 3,
              command: 'moveItem',
              compositionId: null,
              changes: ['items'],
              affectedItemIds: ['clip-0'],
              affectedFrameRanges: [[0, 60]],
            }
            child.emitMessage({ type: 'sessionDelta', openGeneration: 1, delta })
            child.emitMessage({ type: 'undoResult', id: msg.id, delta })
          })
        } else if (msg.type === 'redo') {
          queueMicrotask(() => {
            const delta = {
              revision: 4,
              command: 'moveItem',
              compositionId: null,
              changes: ['items'],
              affectedItemIds: ['clip-0'],
              affectedFrameRanges: [[0, 60]],
            }
            child.emitMessage({ type: 'sessionDelta', openGeneration: 1, delta })
            child.emitMessage({ type: 'redoResult', id: msg.id, delta })
          })
        } else if (msg.type === 'revision') {
          queueMicrotask(() => child.emitMessage({ type: 'revisionResult', id: msg.id, revision: 4 }))
        } else if (msg.type === 'checkJournal') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'checkJournalResult',
              id: msg.id,
              status: {
                exists: true,
                recoverable: true,
                baseRevision: 1,
                entryCount: 2,
                ignoredTruncatedTail: false,
                error: null,
              },
            }),
          )
        } else if (msg.type === 'attachViewport') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'attachViewportResult',
              id: msg.id,
              viewport: {
                viewportKey: msg.viewportKey,
                width: msg.width,
                height: msg.height,
                ring: msg.ring ?? 4,
                pixelFormat: 'bgra',
                surfaceIds: [21, 22],
              },
            }),
          )
        } else if (msg.type === 'detachViewport') {
          queueMicrotask(() => child.emitMessage({ type: 'detachViewportResult', id: msg.id, detached: true }))
        }
      }
      queueMicrotask(() => child.emitReady(8000))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      onSessionDelta: (delta) => deltas.push(delta),
    })

    await host.open(baseOpenParams())
    const child = forkedChildren[0]!

    const delta = await host.applyCommand(
      { op: 'moveItem', composition_id: null, item_id: 'clip-0', new_from: 10, new_track_id: null },
      1,
    )
    expect(delta.revision).toBe(2)
    expect((await host.undo()).revision).toBe(3)
    expect((await host.redo()).revision).toBe(4)
    expect(await host.revision()).toBe(4)
    expect(deltas).toHaveLength(3)

    const journal = await host.checkJournal('/tmp/session.journal')
    expect(journal.recoverable).toBe(true)
    expect(journal.entryCount).toBe(2)

    const vp = await host.attachViewport('source', 640, 360, 2)
    expect(vp.viewportKey).toBe('source')
    expect(vp.surfaceIds).toEqual([21, 22])

    child.emitMessage({
      type: 'frame',
      viewportKey: 'source',
      openGeneration: 1,
      n: 5,
      tick: 1,
      revision: 4,
      request: 1,
      slot: 1,
      generation: 7,
    })
    await new Promise((r) => setTimeout(r, 10))
    expect(sendFrameMock).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ viewportKey: 'source', width: 640, height: 360, n: 5 }),
      expect.any(Function),
    )
    expect(child.posted).toContainEqual({
      type: 'releaseViewport',
      viewportKey: 'source',
      openGeneration: 1,
      slot: 1,
      generation: 7,
    })

    expect(await host.detachViewport('source')).toBe(true)
    await expect(host.attachViewport('invalid-key' as never, 640, 360)).rejects.toThrow(/unknown viewport key/)

    await host.closeAndShutdown()
  })

  it('recovers active EngineSession from journal before reopening viewport after worker crash', async () => {
    const recoveredEvents: Array<{ revision: number; projectJson: string; undoDepth: number; redoDepth: number }> = []
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'openWithJournal') {
          queueMicrotask(() => child.emitMessage({ type: 'openWithJournalResult', id: msg.id, revision: 1 }))
        } else if (msg.type === 'recoverJournal') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'recoverJournalResult',
              id: msg.id,
              revision: 4,
              projectJson: '{"schemaVersion":"2.1","revision":4}',
              undoDepth: 3,
              redoDepth: 0,
            }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9000 + forkedChildren.length))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 1,
      onSessionRecovered: (ev) => recoveredEvents.push(ev),
    })

    await host.openWithJournal('{"schemaVersion":"2.1"}', '/tmp/ws/session.journal.ndjson', { m1: '/tmp/a.mp4' })
    await host.open(baseOpenParams())
    forkedChildren[0]!.emitExit(1)

    await host.waitRecovery()
    const fresh = forkedChildren[1]!
    const types = fresh.posted.map((m) => m.type)
    const recIdx = types.indexOf('recoverJournal')
    const openIdx = types.indexOf('open')
    expect(recIdx).toBeGreaterThanOrEqual(0)
    expect(openIdx).toBeGreaterThan(recIdx)
    expect(recoveredEvents).toEqual([
      {
        revision: 4,
        projectJson: '{"schemaVersion":"2.1","revision":4}',
        undoDepth: 3,
        redoDepth: 0,
      },
    ])

    await host.closeAndShutdown()
  })

  it('recovers active EngineSession after worker crash even when viewport is closed', async () => {
    const recoveredEvents: Array<{ revision: number; projectJson: string; undoDepth: number; redoDepth: number }> = []
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'openWithJournal') {
          queueMicrotask(() => child.emitMessage({ type: 'openWithJournalResult', id: msg.id, revision: 1 }))
        } else if (msg.type === 'recoverJournal') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'recoverJournalResult',
              id: msg.id,
              revision: 6,
              projectJson: '{"schemaVersion":"2.1","revision":6}',
              undoDepth: 2,
              redoDepth: 1,
            }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9100 + forkedChildren.length))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 1,
      onSessionRecovered: (ev) => recoveredEvents.push(ev),
    })

    await host.openWithJournal('{"schemaVersion":"2.1"}', '/tmp/ws/session.journal.ndjson')
    forkedChildren[0]!.emitExit(1)

    await host.waitRecovery()
    const fresh = forkedChildren[1]!
    expect(fresh.posted.some((m) => m.type === 'recoverJournal')).toBe(true)
    expect(fresh.posted.some((m) => m.type === 'open')).toBe(false)
    expect(recoveredEvents).toEqual([
      {
        revision: 6,
        projectJson: '{"schemaVersion":"2.1","revision":6}',
        undoDepth: 2,
        redoDepth: 1,
      },
    ])

    await host.closeAndShutdown()
  })
})
