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
const surfaceTables: Array<{ surfaceIds: number[]; cleared: boolean }> = []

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
      surfaceIds: number[]
      constructor(surfaceIds: number[], _ownerPid?: number) {
        if (surfaceTableShouldThrow) {
          throw new Error('SurfaceTable creation failed')
        }
        this.surfaceIds = surfaceIds
        surfaceTables.push(this)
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
  EngineRefusalError,
  TransportTimeoutError,
  WorkerExitedError,
} from '@editor/host-bridge'
import {
  EngineHost,
  ensureWindowsAddonRuntimeEnv,
  resolvePluginWorkerBinEnv,
  resolveSurfaceAddonPath,
  type EngineOpenParams,
} from '../src/engine-host'
import { handleSessionMessage } from '../src/engine-worker-session'
import type { NativeSession, WorkerContext } from '../src/engine-worker-types'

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
    } else if (msg.type === 'stopPlayback') {
      queueMicrotask(() => {
        child.emitMessage({ type: 'stoppedPlayback', id: msg.id })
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
    expect(recoveredChild.posted[seekIdx]?.request).toBe(6)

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
        } else if (msg.type === 'stopPlayback') {
          queueMicrotask(() => {
            child.emitMessage({ type: 'stoppedPlayback', id: msg.id })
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
    // A native frame may be queued even when the host has no recorded slots.
    expect(child.posted.slice(-2).map((m) => m.type)).toEqual(['stopPlayback', 'close'])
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
    expect(child.posted.slice(-2).map((m) => m.type)).toEqual(['stopPlayback', 'close'])
    expect(child.posted.at(-1)?.viewers).toBe(true)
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

  it('sends a program reverse shuttle under its request, drops frames from earlier requests, and drops it while no engine is open', async () => {
    forkBehavior = (child) => {
      autoRespondOpen(child, 1)
      queueMicrotask(() => child.emitReady(6100))
    }
    const diag: Array<{ event: string; data?: Record<string, unknown> }> = []
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      onDiag: (_source, event, data) => diag.push({ event, data }),
    })

    host.playReverse(40, 2, 1)
    expect(diag.find((d) => d.event === 'cmd.playReverse')?.data).toMatchObject({ frame: 40, speed: 2, dropped: true })

    await host.open(baseOpenParams())
    const child = forkedChildren[0]!
    host.play(10, 2)
    host.playReverse(90, 4, 3)
    expect(child.posted.filter((m) => m.type === 'playReverse')).toEqual([
      { type: 'playReverse', frame: 90, speed: 4, request: 3 },
    ])

    child.emitMessage({ type: 'frame', openGeneration: 1, n: 11, tick: 0, revision: 1, request: 2, slot: 0, generation: 1 })
    expect(sendFrameMock).not.toHaveBeenCalled()
    expect(child.posted.filter((m) => m.type === 'release')).toHaveLength(1)
    child.emitMessage({ type: 'frame', openGeneration: 1, n: 90, tick: 0, revision: 1, request: 3, slot: 1, generation: 2 })
    await vi.waitFor(() => expect(sendFrameMock).toHaveBeenCalledTimes(1))
    expect(sendFrameMock.mock.calls[0]![1]).toMatchObject({ viewportKey: 'program', n: 90, request: 3 })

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

    // The launcher already prepends the application directory. Inserting only
    // the missing bin/ would load its copy of avcodec ahead of the verified one.
    const inherited: NodeJS.ProcessEnv = {
      PATH: `C:\\Tools;${appDir.toUpperCase()};${appDir};C:\\Windows\\System32`,
      EDITOR_FFMPEG_LIBDIR: appDir,
    }
    ensureWindowsAddonRuntimeEnv(addonPath, {
      platform: 'win32',
      execPath: `${appDir}\\Video Editor.exe`,
      env: inherited,
      existsSync: (p) => existing.has(p),
    })
    expect(inherited.PATH).toBe(`${appDir};${binDir};C:\\Tools;C:\\Windows\\System32`)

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

const viewerSpec = (overrides: Record<string, unknown> = {}) => ({
  mediaId: 'clip',
  path: '/tmp/clip.mp4',
  frames: 600,
  rate: { num: 30000, den: 1001 },
  width: 3840,
  height: 2160,
  hasAudio: true,
  renderWidth: 960,
  renderHeight: 540,
  ...overrides,
})

const viewerNativeInfo = (surfaceBase: number) => ({
  frames: 600,
  width: 960,
  height: 540,
  rateNum: 30000,
  rateDen: 1001,
  ring: 4,
  pixelFormat: 'bgra' as const,
  adapter: 'mock',
  surfaceIds: [surfaceBase, surfaceBase + 1, surfaceBase + 2, surfaceBase + 3],
  scopeSurfaceIds: [],
})

/** Answers the worker's viewer requests; `hold` keeps an openViewer reply back until the test releases it. */
function autoRespondViewers(child: MockChild, hold?: (reply: () => void) => void): void {
  let opened = 0
  const origPost = child.postMessage.bind(child)
  child.postMessage = (msg: Record<string, unknown>) => {
    origPost(msg)
    if (msg.type === 'openViewer') {
      opened += 1
      const reply = () =>
        child.emitMessage({
          type: 'viewerOpened',
          id: msg.id,
          info: viewerNativeInfo(100 * opened),
          openMs: 42.5,
          closedReport: null,
        })
      if (hold) hold(reply)
      else queueMicrotask(reply)
    } else if (msg.type === 'closeViewer') {
      queueMicrotask(() =>
        child.emitMessage({ type: 'viewerClosed', id: msg.id, closedReport: null, counts: { threads: 0, decoders: 0, leases: 0 } }),
      )
    } else if (msg.type === 'viewerTelemetry') {
      queueMicrotask(() =>
        child.emitMessage({
          type: 'viewerTelemetryResult',
          id: msg.id,
          telemetry: { samplePosition: 0, timeSeconds: 0, frame: 12, playing: true, peakL: 0.4, peakR: 0.4, rmsL: 0.1, rmsR: 0.1, underruns: 0, headless: false, reverse: true },
        }),
      )
    }
  }
}

function viewerFrame(key: string, viewerGeneration: number, n: number, request: number, slot = 0, generation = n + 1) {
  return { type: 'viewerFrame', viewportKey: key, viewerGeneration, n, tick: 0, revision: 0, request, slot, generation, ready: 0, sentAt: 0 }
}

const flush = () => new Promise((r) => setTimeout(r, 0))

describe('EngineHost media viewers', () => {
  beforeEach(() => {
    forkedChildren.length = 0
    surfaceTables.length = 0
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      autoRespondViewers(child)
      queueMicrotask(() => child.emitReady(5000 + idx))
    }
    surfaceTableShouldThrow = false
    sendFrameMock = vi.fn(async (_t, _f, released) => {
      released()
    })
  })

  it('keeps viewer surfaces apart from the program across program reopen and close, and routes each key by generation and request', async () => {
    const diag: Array<{ event: string; data?: Record<string, unknown> }> = []
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      onDiag: (_source, event, data) => diag.push({ event, data }),
    })
    await host.open(baseOpenParams())
    const source = await host.openViewer('source', viewerSpec())
    const trimIn = await host.openViewer('trim-in', viewerSpec({ renderWidth: 480, renderHeight: 270 }))
    expect(source).toEqual({
      viewportKey: 'source',
      mediaId: 'clip',
      generation: 1,
      openMs: 42.5,
      frames: 600,
      width: 960,
      height: 540,
      rate: { num: 30000, den: 1001 },
      preroll: 2,
    })
    expect(trimIn.generation).toBe(2)
    const child = forkedChildren[0]!
    const opens = child.posted.filter((m) => m.type === 'openViewer')
    expect(opens.map((m) => [m.viewportKey, m.viewerGeneration, m.ring])).toEqual([
      ['source', 1, 4],
      ['trim-in', 2, 4],
    ])
    const sourceTable = surfaceTables.find((t) => t.surfaceIds[0] === 100)!
    const trimTable = surfaceTables.find((t) => t.surfaceIds[0] === 200)!
    expect(diag.some((d) => d.event === 'viewer.open.ok' && d.data?.viewportKey === 'source' && d.data?.openMs === 42.5)).toBe(true)

    host.viewerSeek('source', 10, 1)
    expect(child.posted.at(-1)).toEqual({ type: 'viewerSeek', frame: 10, request: 1, viewportKey: 'source', viewerGeneration: 1 })
    child.emitMessage(viewerFrame('source', 1, 10, 1, 2))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(1)
    expect(sendFrameMock.mock.calls[0]![1]).toMatchObject({ viewportKey: 'source', stream: 'viewer', n: 10, request: 1, width: 960, height: 540 })
    expect(child.posted.at(-1)).toEqual({ type: 'releaseViewer', viewportKey: 'source', viewerGeneration: 1, slot: 2, generation: 11 })

    await host.open(baseOpenParams({ revision: 2 }))
    await host.close()
    expect(sourceTable.cleared).toBe(false)
    expect(trimTable.cleared).toBe(false)
    child.emitMessage(viewerFrame('source', 1, 11, 1))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(2)

    child.emitMessage(viewerFrame('source', 9, 12, 1))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(2)
    expect(child.posted.filter((m) => m.type === 'releaseViewer' && m.viewerGeneration === 9)).toEqual([])

    host.viewerSeek('source', 20, 5)
    child.emitMessage(viewerFrame('source', 1, 13, 4, 1, 77))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(2)
    expect(child.posted.at(-1)).toEqual({ type: 'releaseViewer', viewportKey: 'source', viewerGeneration: 1, slot: 1, generation: 77 })

    host.viewerWarm('source', 0, 40, 6)
    expect(child.posted.at(-1)).toMatchObject({ type: 'viewerWarm', frame: 0, end: 40, request: 6 })
    child.emitMessage(viewerFrame('source', 1, 20, 5))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(3)

    host.viewerPlay('trim-in', 3, { rate: { num: 2, den: 1 } }, 1)
    host.viewerPlayReverse('trim-in', 50, 4, 2)
    host.viewerStop('trim-in', 3)
    host.viewerStartAudio('trim-in', 1, 3)
    host.viewerSetMonitor('trim-in', 0.5, false)
    expect(child.posted.slice(-5)).toEqual([
      { type: 'viewerPlay', frame: 3, request: 1, end: undefined, rateNum: 2, rateDen: 1, loopFrom: undefined, viewportKey: 'trim-in', viewerGeneration: 2 },
      { type: 'viewerPlayReverse', frame: 50, speed: 4, request: 2, viewportKey: 'trim-in', viewerGeneration: 2 },
      { type: 'viewerStop', request: 3, viewportKey: 'trim-in', viewerGeneration: 2 },
      { type: 'viewerStartAudio', request: 1, fromFrame: 3, viewportKey: 'trim-in', viewerGeneration: 2 },
      { type: 'viewerSetMonitor', volume: 0.5, muted: false, viewportKey: 'trim-in', viewerGeneration: 2 },
    ])
    expect((await host.viewerTelemetry('trim-in')).reverse).toBe(true)
    expect((await host.viewerTelemetry('trim-out')).playing).toBe(false)

    await host.closeViewer('source')
    expect(child.posted.at(-1)).toMatchObject({ type: 'closeViewer', viewportKey: 'source' })
    expect(sourceTable.cleared).toBe(true)
    expect(trimTable.cleared).toBe(false)
    expect(host.viewerInfo('source')).toBeNull()
    expect(host.viewerInfo('trim-in')?.generation).toBe(2)
    child.emitMessage(viewerFrame('source', 1, 21, 9))
    child.emitMessage(viewerFrame('trim-in', 2, 50, 3))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(4)
    expect(sendFrameMock.mock.calls[3]![1]).toMatchObject({ viewportKey: 'trim-in', stream: 'viewer', width: 960 })

    const diagnostics = await host.collectDiagnostics()
    const main = diagnostics.main as Record<string, unknown>
    expect(main.framesDelivered).toBe(0)
    expect((main.viewers as Record<string, Record<string, unknown>>)['trim-in']).toMatchObject({ generation: 2, openMs: 42.5, framesDelivered: 1 })

    await host.closeAndShutdown()
    expect(child.posted.find((m) => m.type === 'close' && m.viewers === true)).toBeDefined()
    expect(trimTable.cleared).toBe(true)
  })

  it('drops viewer surfaces and slots when the worker dies, then reopens each viewer under a new generation and reseeks it', async () => {
    const held: Array<() => void> = []
    sendFrameMock = vi.fn(async (_t, _f, released) => {
      held.push(released)
    })
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 1,
    })
    await host.openViewer('source', viewerSpec())
    await host.openViewer('trim-out', viewerSpec())
    host.viewerSetMonitor('source', 0.25, true)
    host.viewerSeek('source', 12, 3)
    host.viewerWarm('source', 0, 30, 4)
    const first = forkedChildren[0]!
    first.emitMessage(viewerFrame('source', 1, 12, 3, 1))
    first.emitMessage(viewerFrame('trim-out', 2, 0, 0, 0))
    await flush()
    expect(held).toHaveLength(2)
    expect(host.releaseFramesHeldByGpuProcess()).toBe(2)
    expect(first.posted.filter((m) => m.type === 'releaseViewer').map((m) => m.viewportKey)).toEqual(['source', 'trim-out'])

    first.emitMessage(viewerFrame('source', 1, 13, 3, 2))
    await flush()
    const tablesBefore = [...surfaceTables]
    first.emitExit(1)
    expect(tablesBefore.every((t) => t.cleared)).toBe(true)
    expect(host.viewerInfo('source')).toBeNull()
    expect(host.releaseFramesHeldByGpuProcess()).toBe(0)

    await host.waitRecovery()
    const fresh = forkedChildren[1]!
    const reopened = fresh.posted.filter((m) => m.type === 'openViewer')
    expect(reopened.map((m) => m.viewportKey).sort()).toEqual(['source', 'trim-out'])
    expect(reopened.every((m) => Number(m.viewerGeneration) > 2)).toBe(true)
    const sourceGen = host.viewerInfo('source')!.generation
    expect(fresh.posted).toContainEqual({ type: 'viewerSeek', frame: 13, request: 4, viewportKey: 'source', viewerGeneration: sourceGen })
    expect(fresh.posted).toContainEqual({ type: 'viewerSetMonitor', volume: 0.25, muted: true, viewportKey: 'source', viewerGeneration: sourceGen })

    fresh.emitMessage(viewerFrame('source', 1, 14, 4))
    fresh.emitMessage(viewerFrame('source', sourceGen, 13, 4))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(4)
    await host.closeAndShutdown()
  })

  it('a viewer opened again on its key while a crashed worker recovers lets the recovery finish and opens once', async () => {
    const settles = (promise: Promise<unknown>) =>
      Promise.race([
        promise.then(
          () => true,
          () => true,
        ),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), 1000)),
      ])
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 10,
    })
    await host.open(baseOpenParams())
    await host.openViewer('source', viewerSpec())
    forkedChildren[0]!.emitExit(1)
    const reopened = host.openViewer('source', viewerSpec({ mediaId: 'next' }))

    expect(await settles(host.waitRecovery())).toBe(true)
    expect((await reopened).mediaId).toBe('next')
    const fresh = forkedChildren[1]!
    expect(
      fresh.posted
        .filter((m) => m.type === 'openViewer')
        .map((m) => [m.viewportKey, (m.spec as { mediaId: string }).mediaId]),
    ).toEqual([['source', 'next']])
    expect(host.viewerInfo('source')?.mediaId).toBe('next')

    host.seek(5, 9)
    host.documentPatch('{"ops":[]}', 2)
    expect(fresh.posted).toContainEqual({ type: 'seek', frame: 5, request: 9 })
    expect(fresh.posted.some((m) => m.type === 'patch' && m.revision === 2)).toBe(true)
    expect(await settles(host.close())).toBe(true)
    await host.closeAndShutdown()
  })

  it('a viewer closed while a crashed worker recovers stays closed, and the others reopen', async () => {
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 10,
    })
    await host.openViewer('source', viewerSpec())
    await host.openViewer('trim-in', viewerSpec())
    forkedChildren[0]!.emitExit(1)
    await host.closeViewer('trim-in')
    await host.waitRecovery()
    const fresh = forkedChildren[1]!
    expect(fresh.posted.filter((m) => m.type === 'openViewer').map((m) => m.viewportKey)).toEqual(['source'])
    expect(host.viewerInfo('trim-in')).toBeNull()
    expect(host.viewerInfo('source')?.generation).toBeGreaterThan(2)
    await host.closeAndShutdown()
  })

  it('runs one open or close per key at a time, so a quick reopen never builds a table from freed surfaces', async () => {
    const replies: Array<() => void> = []
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      autoRespondViewers(child, (reply) => replies.push(reply))
      queueMicrotask(() => child.emitReady(6000 + idx))
    }
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
    })
    const a = host.openViewer('source', viewerSpec({ mediaId: 'a' }))
    const b = host.openViewer('source', viewerSpec({ mediaId: 'b' }))
    const closed = host.closeViewer('source')
    const other = host.openViewer('trim-in', viewerSpec({ mediaId: 'c' }))
    await vi.waitFor(() => expect(replies).toHaveLength(2))
    const child = forkedChildren[0]!
    expect(child.posted.filter((m) => m.type === 'openViewer').map((m) => (m.spec as { mediaId: string }).mediaId)).toEqual(['a', 'c'])
    replies[0]!()
    expect((await a).mediaId).toBe('a')
    await vi.waitFor(() => expect(replies).toHaveLength(3))
    expect(child.posted.some((m) => m.type === 'closeViewer')).toBe(false)
    replies[2]!()
    expect((await b).generation).toBe(3)
    await closed
    const order = child.posted
      .filter((m) => m.type === 'openViewer' || m.type === 'closeViewer')
      .map((m) => `${String(m.type)}:${String(m.viewportKey)}`)
    expect(order).toEqual(['openViewer:source', 'openViewer:trim-in', 'openViewer:source', 'closeViewer:source'])
    expect(surfaceTables.filter((t) => t.surfaceIds[0] === 100 || t.surfaceIds[0] === 300).every((t) => t.cleared)).toBe(true)
    replies[1]!()
    expect((await other).viewportKey).toBe('trim-in')
    expect(host.viewerInfo('source')).toBeNull()
    await host.closeAndShutdown()
  })

  it('a viewer opened again by a reloaded renderer, which numbers its requests from 1 again, shows its frames', async () => {
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
    })
    await host.openViewer('source', viewerSpec())
    const child = forkedChildren[0]!
    host.viewerSeek('source', 30, 40)
    child.emitMessage(viewerFrame('source', 1, 30, 40))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(1)

    const reopened = await host.openViewer('source', viewerSpec())
    host.viewerSeek('source', 5, 1)
    child.emitMessage(viewerFrame('source', reopened.generation, 5, 1))
    await flush()
    expect(sendFrameMock).toHaveBeenCalledTimes(2)
    expect(sendFrameMock.mock.calls[1]![1]).toMatchObject({ viewportKey: 'source', n: 5, request: 1 })
    const viewers = (await host.collectDiagnostics()).main as { viewers: Record<string, Record<string, unknown>> }
    expect(viewers.viewers.source).toMatchObject({ framesDroppedStale: 0, position: 5 })
    await host.closeAndShutdown()
  })

  it('closes every viewer for a renderer that went away, so the engine holds none of them', async () => {
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
    })
    await host.openViewer('source', viewerSpec())
    await host.openViewer('trim-in', viewerSpec())
    const child = forkedChildren[0]!
    await host.closeAllViewers()
    expect(
      child.posted
        .filter((m) => m.type === 'closeViewer')
        .map((m) => m.viewportKey)
        .sort(),
    ).toEqual(['source', 'trim-in'])
    expect(surfaceTables.map((t) => t.cleared)).toEqual([true, true])
    expect(host.viewerInfo('source')).toBeNull()
    expect(host.viewerInfo('trim-in')).toBeNull()
    expect(((await host.collectDiagnostics()).main as { viewers: Record<string, unknown> }).viewers).toEqual({})
    await host.closeAllViewers()
    expect(child.posted.filter((m) => m.type === 'closeViewer')).toHaveLength(2)
    await host.closeAndShutdown()
  })

  it('refuses a key that is not a viewer and a file without an absolute path', async () => {
    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
    })
    await expect(host.openViewer('program' as never, viewerSpec())).rejects.toThrow(/not a media viewer key/)
    await expect(host.openViewer('source', viewerSpec({ path: 'clip.mp4' }))).rejects.toThrow(/absolute path/)
    expect(forkedChildren.flatMap((c) => c.posted).some((m) => m.type === 'openViewer')).toBe(false)
    await host.closeAndShutdown()
  })

  it('classifies worker errors as EngineRefusalError, exits as WorkerExitedError, timeouts as TransportTimeoutError, and serves sessionSnapshot (#10/#48)', async () => {
    forkBehavior = (child) => {
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'openWithJournal') {
          queueMicrotask(() =>
            child.emitMessage({ type: 'error', id: msg.id, message: 'the item `clip-b` is reversed' }),
          )
        } else if (msg.type === 'sessionSnapshot') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'sessionSnapshotResult',
              id: msg.id,
              revision: 7,
              projectJson: '{"schemaVersion":"2.1"}',
              undoDepth: 3,
              redoDepth: 1,
            }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9100))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => null,
      startupTimeoutMs: 30,
      maxRestarts: 0,
    })

    await expect(host.openWithJournal('{}', '/tmp/j.ndjson')).rejects.toBeInstanceOf(EngineRefusalError)

    const snap = await host.sessionSnapshot('comp-1')
    expect(snap).toEqual({
      revision: 7,
      projectJson: '{"schemaVersion":"2.1"}',
      undoDepth: 3,
      redoDepth: 1,
    })

    // In-flight applyCommand when worker exits rejects with WorkerExitedError.
    const pendingApply = host.applyCommand({ op: 'setProjectMetadata', master_bus_db: -3 })
    await vi.waitFor(() =>
      expect(forkedChildren[0]!.posted.some((m) => m.type === 'applyCommand')).toBe(true),
    )
    forkedChildren[0]!.emitExit(1)
    await expect(pendingApply).rejects.toBeInstanceOf(WorkerExitedError)

    // Startup timeout rejects with TransportTimeoutError.
    forkBehavior = () => {}
    await expect(host.applyCommand({ op: 'setProjectMetadata', master_bus_db: -3 })).rejects.toBeInstanceOf(
      TransportTimeoutError,
    )

    await host.closeAndShutdown()
  })

  it('fires a cleanup closeViewer RPC when openViewer times out so the worker never leaks an orphaned handle (#11)', async () => {
    let closeRejects = false
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'closeViewer') {
          queueMicrotask(() => {
            if (closeRejects) {
              child.emitMessage({ type: 'error', id: msg.id, message: 'viewer already gone' })
            } else {
              child.emitMessage({
                type: 'viewerClosed',
                id: msg.id,
                closedReport: null,
                counts: { threads: 0, decoders: 0, leases: 0 },
              })
            }
          })
        }
        // Intentionally never reply to openViewer so the host hits viewerOpenTimeoutMs.
      }
      queueMicrotask(() => child.emitReady(9200 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      viewerOpenTimeoutMs: 25,
    })

    await expect(host.openViewer('source', viewerSpec())).rejects.toBeInstanceOf(TransportTimeoutError)
    const child = forkedChildren[0]!
    expect(child.posted.some((m) => m.type === 'openViewer' && m.viewportKey === 'source')).toBe(true)
    expect(child.posted.some((m) => m.type === 'closeViewer' && m.viewportKey === 'source')).toBe(true)
    expect(host.viewerInfo('source')).toBeNull()

    // Cleanup errors from closeViewer must be swallowed cleanly without unhandled rejections.
    closeRejects = true
    await expect(host.openViewer('trim-in', viewerSpec())).rejects.toBeInstanceOf(TransportTimeoutError)
    expect(child.posted.some((m) => m.type === 'closeViewer' && m.viewportKey === 'trim-in')).toBe(true)
    await flush()

    await host.closeAndShutdown()
  })

  it('resolves EDITOR_AUDIO_WORKER_BIN and EDITOR_OFX_WORKER_BIN for packaged and dev layouts (ARCH-04)', () => {
    const packagedWin = resolvePluginWorkerBinEnv(
      'C:\\App\\resources\\app\\electron\\editor_bridge.node',
      {
        platform: 'win32',
        execPath: 'C:\\App\\Video Editor.exe',
        resourcesPath: 'C:\\App\\resources',
        env: {},
        existsSync: (p) =>
          p === 'C:\\App\\resources\\app\\bin\\editor-audio-worker.exe' ||
          p === 'C:\\App\\resources\\app\\bin\\editor-ofx-worker.exe',
      },
    )
    expect(packagedWin).toEqual({
      EDITOR_AUDIO_WORKER_BIN: 'C:\\App\\resources\\app\\bin\\editor-audio-worker.exe',
      EDITOR_OFX_WORKER_BIN: 'C:\\App\\resources\\app\\bin\\editor-ofx-worker.exe',
    })

    const devMac = resolvePluginWorkerBinEnv(
      '/repo/video-editor/desktop/packages/electron-main/editor_bridge.node',
      {
        platform: 'darwin',
        execPath: '/usr/local/bin/electron',
        env: {},
        existsSync: (p) =>
          p === '/repo/video-editor/target/release/editor-audio-worker' ||
          p === '/repo/video-editor/target/debug/editor-ofx-worker',
      },
    )
    expect(devMac).toEqual({
      EDITOR_AUDIO_WORKER_BIN: '/repo/video-editor/target/release/editor-audio-worker',
      EDITOR_OFX_WORKER_BIN: '/repo/video-editor/target/debug/editor-ofx-worker',
    })

    const envOverride = resolvePluginWorkerBinEnv('/app/addon.node', {
      platform: 'darwin',
      env: {
        EDITOR_AUDIO_WORKER_BIN: '/custom/audio-worker',
        EDITOR_OFX_WORKER_BIN: '/custom/ofx-worker',
      },
      existsSync: (p) => p === '/custom/audio-worker' || p === '/custom/ofx-worker',
    })
    expect(envOverride).toEqual({
      EDITOR_AUDIO_WORKER_BIN: '/custom/audio-worker',
      EDITOR_OFX_WORKER_BIN: '/custom/ofx-worker',
    })
  })

  it('delivers sessionDelta before open and during openInFlight via sessionEpoch, skips legacy replay when session active, and preserves saved project on recovery fallback (ARCH-07)', async () => {
    const receivedDeltas: unknown[] = []
    let releaseSecondOpen: (() => void) | null = null
    let openCount = 0
    let recoverShouldFail = true
    const reopenedPayloads: string[] = []

    forkBehavior = (child, idx) => {
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'openWithJournal') {
          reopenedPayloads.push(String(msg.projectJson ?? ''))
          queueMicrotask(() => child.emitMessage({ type: 'openWithJournalResult', id: msg.id, revision: 1 }))
        } else if (msg.type === 'saveProject') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'saveProjectResult',
              id: msg.id,
              revision: 5,
              projectJson: '{"saved":true,"rev":5}',
            }),
          )
        } else if (msg.type === 'recoverJournal') {
          queueMicrotask(() => {
            if (recoverShouldFail) {
              child.emitMessage({ type: 'error', id: msg.id, message: 'journal locked' })
            } else {
              child.emitMessage({ type: 'recoverJournalResult', id: msg.id, revision: 5, projectJson: '{"saved":true,"rev":5}' })
            }
          })
        } else if (msg.type === 'applyCommand') {
          const delta = {
            revision: 2,
            command: 'setProjectMetadata',
            compositionId: null,
            changes: ['metadata'],
            affectedItemIds: [],
            affectedFrameRanges: [],
          }
          queueMicrotask(() => {
            child.emitMessage({
              type: 'sessionDelta',
              openGeneration: 99, // intentionally mismatched with activeOpenGeneration === 0
              sessionEpoch: msg.sessionEpoch,
              delta,
            })
            child.emitMessage({ type: 'applyCommandResult', id: msg.id, delta })
          })
        } else if (msg.type === 'open') {
          openCount += 1
          const myOpen = openCount
          const finish = () =>
            child.emitMessage({
              type: 'opened',
              id: msg.id,
              info: mockInfo,
              openGeneration: myOpen,
              usedSession: true,
              closedReport: null,
            })
          if (myOpen === 2) {
            releaseSecondOpen = finish
          } else {
            queueMicrotask(finish)
          }
        } else if (msg.type === 'cacheStatus') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'cacheStatusResult',
              id: msg.id,
              status: {
                cachedRanges: [],
                cachedFrames: 0,
                budgetBytes: 0,
                usedBytes: 0,
                active: false,
                state: 'idle',
                currentFrame: null,
                rangeStart: 0,
                rangeEnd: 0,
                totalFrames: 120,
                version: 0,
              },
            }),
          )
        } else if (msg.type === 'stopPlayback') {
          queueMicrotask(() => child.emitMessage({ type: 'stoppedPlayback', id: msg.id }))
        } else if (msg.type === 'close') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'closed',
              id: msg.id,
              closedReport: null,
              counts: { threads: 0, decoders: 0, leases: 0 },
            }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9300 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 5,
      onSessionDelta: (d) => receivedDeltas.push(d),
    })

    // 1. Open session before any viewport open() -> applyCommand delta must NOT be dropped!
    await host.openWithJournal('{"initial":true}', '/tmp/test.journal')
    await host.applyCommand({ op: 'setProjectMetadata', master_bus_db: -2 })
    expect(receivedDeltas).toHaveLength(1)

    // 2. Save project -> updates activeSession.projectJson
    await host.saveProject('/tmp/nonexistent-saved-project.json')

    // 3. First viewport open completes, then a legacy snapshot is recorded while a session is active.
    await host.open(baseOpenParams({ project: '{"initial":true}', revision: 1 }))
    host.documentSnapshot('{"staleLegacySnapshot":true}', 99)

    // 4. Start second open (held in flight -> activeOpenGeneration === 0): applyCommand delta must still arrive!
    const open2 = host.open(baseOpenParams({ project: '{"initial":true}', revision: 2 }))
    await vi.waitFor(() => expect(releaseSecondOpen).not.toBeNull())
    await host.applyCommand({ op: 'setProjectMetadata', master_bus_db: -4 })
    expect(receivedDeltas).toHaveLength(2)
    releaseSecondOpen!()
    await open2

    // No legacy snapshot replay should be posted after open2 when activeSession/usedSession is active.
    const child0 = forkedChildren[0]!
    const open2Idx = child0.posted.findLastIndex((m) => m.type === 'open')
    const legacyReplaysAfterOpen2 = child0.posted
      .slice(open2Idx + 1)
      .filter((m) => m.type === 'snapshot' || m.type === 'patch')
    expect(legacyReplaysAfterOpen2).toHaveLength(0)

    // 5. Simulate worker crash with journal fallback -> must reopen with saved JSON, NOT initial JSON!
    child0.emitExit(1)
    await host.waitRecovery()
    expect(reopenedPayloads[reopenedPayloads.length - 1]).toBe('{"saved":true,"rev":5}')

    await host.closeAndShutdown()
  })

  it('clears previous SurfaceTables at start/failure of openInternal and releases early frames/scopes arriving before opened ack (GPU-13)', async () => {
    let secondOpenShouldReject = true
    let openCounter = 0

    forkBehavior = (child, idx) => {
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'open') {
          openCounter += 1
          const myOpen = openCounter
          queueMicrotask(() => {
            if (myOpen === 2 && secondOpenShouldReject) {
              // Emit early frame & scopeFrame from generation 2 BEFORE rejecting/acking!
              child.emitMessage({
                type: 'frame',
                viewportKey: 'program',
                openGeneration: 2,
                n: 0,
                tick: 0,
                revision: 1,
                request: 1,
                slot: 3,
                generation: 7,
              })
              child.emitMessage({
                type: 'scopeFrame',
                viewportKey: 'scopes',
                openGeneration: 2,
                mode: 'parade',
                slot: 1,
                generation: 4,
              })
              child.emitMessage({ type: 'error', id: msg.id, message: 'open failed' })
              return
            }
            child.emitMessage({
              type: 'opened',
              id: msg.id,
              info: mockInfo,
              openGeneration: myOpen,
              closedReport: null,
            })
          })
        } else if (msg.type === 'cacheStatus') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'cacheStatusResult',
              id: msg.id,
              status: {
                cachedRanges: [],
                cachedFrames: 0,
                budgetBytes: 0,
                usedBytes: 0,
                active: false,
                state: 'idle',
                currentFrame: null,
                rangeStart: 0,
                rangeEnd: 0,
                totalFrames: 120,
                version: 0,
              },
            }),
          )
        } else if (msg.type === 'stopPlayback') {
          queueMicrotask(() => child.emitMessage({ type: 'stoppedPlayback', id: msg.id }))
        } else if (msg.type === 'close') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'closed',
              id: msg.id,
              closedReport: null,
              counts: { threads: 0, decoders: 0, leases: 0 },
            }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9400 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
    })

    await host.open(baseOpenParams())
    expect(surfaceTables.length).toBeGreaterThanOrEqual(1)
    const firstProgramTable = surfaceTables[0]!
    expect(firstProgramTable.cleared).toBe(false)

    // Second open fails after emitting early gen-2 frame + scopeFrame while activeOpenGeneration === 0.
    await expect(host.open(baseOpenParams({ revision: 2 }))).rejects.toThrow('open failed')
    // Previous SurfaceTable MUST have been cleared so NT/IOSurface handles never leak!
    expect(firstProgramTable.cleared).toBe(true)

    // Early gen-2 ring slots MUST have been released back to the worker!
    const child = forkedChildren[0]!
    expect(
      child.posted.some(
        (m) => m.type === 'release' && m.openGeneration === 2 && m.slot === 3 && m.generation === 7,
      ),
    ).toBe(true)
    expect(
      child.posted.some(
        (m) => m.type === 'releaseScope' && m.openGeneration === 2 && m.slot === 1 && m.generation === 4,
      ),
    ).toBe(true)

    secondOpenShouldReject = false
    await host.closeAndShutdown()
  })

  it('does not wipe or reinitialize the journal when crash recovery times out', async () => {
    const recoveredEvents: unknown[] = []
    const commandErrors: Array<{ cmd: string; message: string }> = []
    const diag: Array<{ event: string; data?: Record<string, unknown> }> = []
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'openWithJournal') {
          queueMicrotask(() => child.emitMessage({ type: 'openWithJournalResult', id: msg.id, revision: 1 }))
        }
      }
      queueMicrotask(() => child.emitReady(9500 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 1,
      recoveryTimeoutMs: 40,
      onSessionRecovered: (ev) => recoveredEvents.push(ev),
      onCommandError: (cmd, message) => commandErrors.push({ cmd, message }),
      onDiag: (_source, event, data) => diag.push({ event, data }),
    })

    await host.openWithJournal('{"schemaVersion":"2.1"}', '/tmp/ws/session.journal.ndjson')
    forkedChildren[0]!.emitExit(1)

    await host.waitRecovery()
    const fresh = forkedChildren[1]!
    expect(fresh.posted.some((m) => m.type === 'recoverJournal')).toBe(true)
    expect(fresh.posted.some((m) => m.type === 'openWithJournal')).toBe(false)
    expect(recoveredEvents).toEqual([
      expect.objectContaining({
        recoveryTimedOut: true,
        projectJson: '',
        recoveryWarning: expect.any(String),
      }),
    ])
    expect(commandErrors.some((e) => e.cmd === 'recover')).toBe(true)
    expect(diag.some((d) => d.event === 'worker.recover_timeout')).toBe(true)

    await host.closeAndShutdown()
  })

  it('surfaces fallback metadata and quarantined path when crash recovery hits corrupt journal', async () => {
    const recoveredEvents: Array<Record<string, unknown>> = []
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
      const origPost = child.postMessage.bind(child)
      child.postMessage = (msg) => {
        origPost(msg)
        if (msg.type === 'openWithJournal') {
          queueMicrotask(() =>
            child.emitMessage({
              type: 'openWithJournalResult',
              id: msg.id,
              revision: 1,
              ...(idx > 0
                ? {
                    recoveryNotice: {
                      partialRecovery: false,
                      reason: 'corrupt header',
                      quarantinedPath: '/tmp/ws/session.quarantined-1-1.jsonl',
                    },
                  }
                : {}),
            }),
          )
        } else if (msg.type === 'recoverJournal') {
          queueMicrotask(() =>
            child.emitMessage({ type: 'error', id: msg.id, message: 'journal checksum mismatch' }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9600 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 1,
      onSessionRecovered: (ev) => recoveredEvents.push(ev as unknown as Record<string, unknown>),
    })

    await host.openWithJournal('{"schemaVersion":"2.1"}', '/tmp/ws/session.journal.ndjson')
    forkedChildren[0]!.emitExit(1)
    await host.waitRecovery()

    expect(recoveredEvents).toEqual([
      {
        revision: 1,
        projectJson: '{"schemaVersion":"2.1"}',
        undoDepth: 0,
        redoDepth: 0,
        compositionDepths: {},
        fallback: true,
        recoveryWarning: 'journal checksum mismatch',
        quarantinedJournalPath: '/tmp/ws/session.quarantined-1-1.jsonl',
      },
    ])

    await host.closeAndShutdown()
  })

  it('forwards per-composition undo/redo depths and partial recovery notice after worker crash', async () => {
    const recoveredEvents: Array<Record<string, unknown>> = []
    forkBehavior = (child, idx) => {
      autoRespondOpen(child, idx + 1)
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
              revision: 5,
              projectJson: '{"schemaVersion":"2.1","revision":5}',
              undoDepth: 0,
              redoDepth: 0,
              compositionDepths: { 'comp-b': { undoDepth: 3, redoDepth: 1 } },
              recoveryNotice: {
                partialRecovery: true,
                reason: 'corrupt record at line 4',
                quarantinedPath: '/tmp/ws/session.quarantined-2-1.jsonl',
              },
            }),
          )
        }
      }
      queueMicrotask(() => child.emitReady(9700 + idx))
    }

    const host = new EngineHost({
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => ({}) as never,
      restartBackoffMs: 1,
      onSessionRecovered: (ev) => recoveredEvents.push(ev as unknown as Record<string, unknown>),
    })

    await host.openWithJournal('{"schemaVersion":"2.1"}', '/tmp/ws/session.journal.ndjson')
    forkedChildren[0]!.emitExit(1)
    await host.waitRecovery()

    expect(recoveredEvents).toEqual([
      {
        revision: 5,
        projectJson: '{"schemaVersion":"2.1","revision":5}',
        undoDepth: 0,
        redoDepth: 0,
        compositionDepths: { 'comp-b': { undoDepth: 3, redoDepth: 1 } },
        partialRecovery: true,
        recoveryWarning: 'corrupt record at line 4',
        quarantinedJournalPath: '/tmp/ws/session.quarantined-2-1.jsonl',
      },
    ])

    await host.closeAndShutdown()
  })

  it('collects per-composition depths and recovery notice inside worker session handler', () => {
    const projectJson = JSON.stringify({
      schemaVersion: '2.1',
      timeline: { tracks: [], items: [], compositions: [{ id: 'comp-b' }] },
    })
    const replies: Array<Record<string, unknown>> = []
    const makeSession = (withHistoryDepths: boolean): NativeSession => ({
      openWithJournal: () => 1,
      recoverJournal: () => 4,
      discardJournal: () => true,
      applyCommand: () => '{}',
      undo: () => '{}',
      redo: () => '{}',
      revision: () => 4,
      undoDepth: (cid) => (cid === 'comp-b' ? 3 : 0),
      redoDepth: (cid) => (cid === 'comp-b' ? 1 : 2),
      projectJson: () => projectJson,
      saveProject: () => 4,
      ...(withHistoryDepths
        ? {
            historyDepths: () => ({ 'comp-b': { undoDepth: 3, redoDepth: 1 } }),
            lastRecoveryNotice: () => ({
              partialRecovery: true,
              reason: 'corrupt line 3',
              quarantinedPath: '/tmp/ws/session.quarantined-3-1.jsonl',
            }),
          }
        : {}),
    })

    const makeCtx = (session: NativeSession): WorkerContext => {
      function MockEngineSession() {
        return session
      }
      return {
        addon: {
          EngineSession: MockEngineSession,
        },
        port: { postMessage: () => {} },
        state: {
          session: null,
          playback: null,
          generation: 1,
          sessionMedia: {},
        },
      } as unknown as WorkerContext
    }

    const ctxPrimary = makeCtx(makeSession(true))
    expect(
      handleSessionMessage(
        ctxPrimary,
        { type: 'recoverJournal', projectJson, journalPath: '/tmp/ws/j.jsonl' },
        (payload) => replies.push(payload),
      ),
    ).toBe(true)
    expect(replies[0]).toMatchObject({
      type: 'recoverJournalResult',
      revision: 4,
      undoDepth: 0,
      redoDepth: 2,
      compositionDepths: { 'comp-b': { undoDepth: 3, redoDepth: 1 } },
      recoveryNotice: {
        partialRecovery: true,
        reason: 'corrupt line 3',
        quarantinedPath: '/tmp/ws/session.quarantined-3-1.jsonl',
      },
    })

    const ctxFallback = makeCtx(makeSession(false))
    ctxFallback.state.session = makeSession(false)
    expect(
      handleSessionMessage(ctxFallback, { type: 'sessionSnapshot', compositionId: 'comp-b' }, (payload) =>
        replies.push(payload),
      ),
    ).toBe(true)
    expect(replies[1]).toMatchObject({
      type: 'sessionSnapshotResult',
      undoDepth: 3,
      redoDepth: 1,
      compositionDepths: { 'comp-b': { undoDepth: 3, redoDepth: 1 } },
    })
  })

  it('resolves minimal SurfaceTable addon in order: explicit -> env -> sibling -> fallback', () => {
    const existing = new Set<string>([
      '/opt/explicit/editor_surface_table.node',
      '/opt/env/editor_surface_table.node',
      '/app/dist/editor_surface_table.node',
      'C:\\App\\dist\\editor_surface_table.node',
    ])
    const existsSync = (p: string) => existing.has(p)

    expect(
      resolveSurfaceAddonPath('/app/dist/editor_bridge.node', '/opt/explicit/editor_surface_table.node', {
        env: { EDITOR_SURFACE_ADDON: '/opt/env/editor_surface_table.node' },
        platform: 'darwin',
        existsSync,
      }),
    ).toBe('/opt/explicit/editor_surface_table.node')

    expect(
      resolveSurfaceAddonPath('/app/dist/editor_bridge.node', '/missing/explicit.node', {
        env: { EDITOR_SURFACE_ADDON: '/opt/env/editor_surface_table.node' },
        platform: 'darwin',
        existsSync,
      }),
    ).toBe('/opt/env/editor_surface_table.node')

    expect(
      resolveSurfaceAddonPath('/app/dist/editor_bridge.node', undefined, {
        env: {},
        platform: 'darwin',
        existsSync,
      }),
    ).toBe('/app/dist/editor_surface_table.node')

    expect(
      resolveSurfaceAddonPath('C:\\App\\dist\\editor_bridge.node', undefined, {
        env: {},
        platform: 'win32',
        existsSync,
      }),
    ).toBe('C:\\App\\dist\\editor_surface_table.node')

    expect(
      resolveSurfaceAddonPath('/no-sibling/editor_bridge.node', undefined, {
        env: {},
        platform: 'darwin',
        existsSync,
      }),
    ).toBe('/no-sibling/editor_bridge.node')
  })
})
