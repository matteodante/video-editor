import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { sharedTexture, type WebFrameMain } from 'electron'
import type { ViewportAttachment } from '@editor/host-bridge'

interface FakeImportedRecord {
  id: number
  textureInfo: unknown
  mainReleased: boolean
  releaseCalls: number
  consumerRefs: Map<string, () => void>
  allReferencesReleased?: () => void
  allReleasedCount: number
  fireAllReleasedAsync: boolean
  releaseThrows: boolean
}

let nextTextureId = 1
let importBehavior: ((options: { textureInfo: unknown; allReferencesReleased?: () => void }) => FakeImportedRecord) | null = null
let sendBehavior:
  | ((
      frame: WebFrameMain,
      record: FakeImportedRecord,
      tags: Record<string, unknown>,
      acquireConsumerRef: (label: string) => () => void,
    ) => Promise<void>)
  | null = null
const importedRecords: FakeImportedRecord[] = []
const importedByObject = new WeakMap<object, FakeImportedRecord>()

function maybeFireAllReleased(record: FakeImportedRecord): void {
  if (!record.mainReleased || record.consumerRefs.size > 0 || record.allReleasedCount > 0) return
  const fire = () => {
    if (record.allReleasedCount > 0) return
    record.allReleasedCount += 1
    record.allReferencesReleased?.()
  }
  if (record.fireAllReleasedAsync) {
    queueMicrotask(fire)
  } else {
    fire()
  }
}

function createFakeImported(options: {
  textureInfo: unknown
  allReferencesReleased?: () => void
  fireAllReleasedAsync?: boolean
  releaseThrows?: boolean
}): { imported: { textureId: string; release: () => void }; record: FakeImportedRecord } {
  const id = nextTextureId++
  const record: FakeImportedRecord = {
    id,
    textureInfo: options.textureInfo,
    mainReleased: false,
    releaseCalls: 0,
    consumerRefs: new Map(),
    allReferencesReleased: options.allReferencesReleased,
    allReleasedCount: 0,
    fireAllReleasedAsync: options.fireAllReleasedAsync ?? false,
    releaseThrows: options.releaseThrows ?? false,
  }
  importedRecords.push(record)
  const imported = {
    textureId: `tex-${id}`,
    release: () => {
      record.releaseCalls += 1
      record.mainReleased = true
      if (record.releaseThrows) {
        throw new Error('GPU release IPC failed')
      }
      maybeFireAllReleased(record)
    },
  }
  importedByObject.set(imported, record)
  return { imported, record }
}

vi.mock('electron', () => ({
  sharedTexture: {
    importSharedTexture: vi.fn((options: { textureInfo: unknown; allReferencesReleased?: () => void }) => {
      if (importBehavior) {
        const record = importBehavior(options)
        const imported = {
          textureId: `tex-${record.id}`,
          release: () => {
            record.releaseCalls += 1
            record.mainReleased = true
            if (record.releaseThrows) {
              throw new Error('GPU release IPC failed')
            }
            maybeFireAllReleased(record)
          },
        }
        importedByObject.set(imported, record)
        return imported
      }
      return createFakeImported(options).imported
    }),
    sendSharedTexture: vi.fn(
      (
        options: { frame: WebFrameMain; importedSharedTexture: object },
        tags: Record<string, unknown>,
      ): Promise<void> => {
        const record = importedByObject.get(options.importedSharedTexture)
        if (!record) {
          return Promise.reject(new Error('unknown imported shared texture'))
        }
        const acquireConsumerRef = (label: string): (() => void) => {
          const releaseRef = () => {
            if (!record.consumerRefs.delete(label)) return
            maybeFireAllReleased(record)
          }
          record.consumerRefs.set(label, releaseRef)
          return releaseRef
        }
        if (sendBehavior) {
          return sendBehavior(options.frame, record, tags, acquireConsumerRef)
        }
        acquireConsumerRef(String(tags.viewportKey ?? 'program'))
        return Promise.resolve()
      },
    ),
  },
}))

import { sendEngineFrame, setSecondMonitorFrameTarget, type EngineFrameHandle } from '../src/frames'
import {
  createProgramFrameState,
  deliverProgramFrame,
  deliverScopeFrame,
  setViewportTable,
  waitForInFlightSlotsDrain,
  type FrameDeliveryHostView,
} from '../src/engine-host-frames'

const primaryFrame = { frameId: 1 } as unknown as WebFrameMain
const secondMonitorFrame = { frameId: 2 } as unknown as WebFrameMain

function makeFrameHandle(overrides: Partial<EngineFrameHandle> = {}): EngineFrameHandle {
  return {
    viewportKey: 'program',
    stream: 'video',
    n: 12,
    tick: 1,
    revision: 3,
    request: 4,
    handle: new Uint8Array([1, 2, 3, 4]),
    width: 1920,
    height: 1080,
    pixelFormat: 'bgra',
    ...overrides,
  }
}

function makeHostAndState() {
  const posted: Array<Record<string, unknown>> = []
  const diags: Array<{ event: string; payload: Record<string, unknown> }> = []
  let onSendErrors = 0
  const child = {} as FrameDeliveryHostView['child']
  const host: FrameDeliveryHostView = {
    options: {
      workerScript: '/mock/worker.cjs',
      addonPath: '/mock/addon.node',
      getTargetFrame: () => primaryFrame,
      onDiag: (_src, event, payload) => {
        diags.push({ event, payload: payload ?? {} })
      },
      onSendError: () => {
        onSendErrors += 1
      },
    },
    child,
    workerReady: true,
    workerEpoch: 1,
    activeOpenGeneration: 1,
    activeInfo: {
      frames: 100,
      width: 1920,
      height: 1080,
      rateNum: 30,
      rateDen: 1,
      ring: 4,
      pixelFormat: 'bgra',
      adapter: 'mock',
      surfaceIds: [10, 11, 12, 13],
      scopeSurfaceIds: [20, 21],
    },
    openInFlight: false,
    lastRequest: 4,
    lastSeekFrame: 0,
    framesSendErrors: 0,
    post: (msg) => {
      posted.push(msg)
    },
  }
  const state = createProgramFrameState()
  const MockSurfaceTable = class {
    handleFor(slot: number): Buffer {
      return Buffer.from([slot])
    }
    clear(): void {}
  }
  const programAttachment: ViewportAttachment = {
    viewportKey: 'program',
    width: 1920,
    height: 1080,
    ring: 4,
    pixelFormat: 'bgra',
    surfaceIds: [10, 11, 12, 13],
  }
  const scopeAttachment: ViewportAttachment = {
    viewportKey: 'scopes',
    width: 640,
    height: 360,
    ring: 2,
    pixelFormat: 'bgra',
    surfaceIds: [20, 21],
  }
  setViewportTable(state, MockSurfaceTable as never, 1234, programAttachment)
  setViewportTable(state, MockSurfaceTable as never, 1234, scopeAttachment)
  return {
    host,
    state,
    posted,
    diags,
    getOnSendErrors: () => onSendErrors,
  }
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve()
  await Promise.resolve()
  await new Promise((resolve) => setTimeout(resolve, 0))
}

describe('shared texture refcount release safety (frames + engine-host-frames)', () => {
  beforeEach(() => {
    importedRecords.length = 0
    importBehavior = null
    sendBehavior = null
    setSecondMonitorFrameTarget(null)
    vi.mocked(sharedTexture.importSharedTexture).mockClear()
    vi.mocked(sharedTexture.sendSharedTexture).mockClear()
  })

  afterEach(() => {
    setSecondMonitorFrameTarget(null)
  })

  it('keeps GPU slot held when primary send rejects while second monitor succeeds until second monitor releases its ref', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    let releaseSecondMonitorRef: (() => void) | null = null
    let resolveSecondSend!: () => void
    const secondSendPending = new Promise<void>((resolve) => {
      resolveSecondSend = resolve
    })

    sendBehavior = (frame, _record, _tags, acquireConsumerRef) => {
      if (frame === primaryFrame) {
        return Promise.reject(new Error('primary frame navigated'))
      }
      return secondSendPending.then(() => {
        releaseSecondMonitorRef = acquireConsumerRef('second-monitor')
      })
    }

    const { host, state, posted, getOnSendErrors } = makeHostAndState()
    deliverProgramFrame(host, state, {
      viewportKey: 'program',
      openGeneration: 1,
      slot: 2,
      generation: 7,
      n: 12,
      tick: 1,
      revision: 3,
      request: 4,
    })

    // Primary already rejected, but second-monitor transfer is still in flight:
    // main must NOT call imported.release() or release the GPU slot yet.
    // Two independent imported handles keep each window's release callback decoupled.
    await flushMicrotasks()
    expect(importedRecords).toHaveLength(2)
    expect(importedRecords[0]!.releaseCalls).toBe(0)
    expect(importedRecords[1]!.releaseCalls).toBe(0)
    expect(posted.filter((m) => m.type === 'release')).toHaveLength(0)
    expect(state.inFlightSlots.size).toBe(1)

    // Second-monitor transfer finishes and holds an active renderer reference.
    // Main releases both handles, records the primary send error, and STILL keeps the GPU slot held.
    resolveSecondSend()
    await flushMicrotasks()
    expect(importedRecords[0]!.releaseCalls).toBe(1)
    expect(importedRecords[1]!.releaseCalls).toBe(1)
    expect(host.framesSendErrors).toBe(1)
    expect(getOnSendErrors()).toBe(1)
    expect(posted.filter((m) => m.type === 'release')).toHaveLength(0)
    expect(state.inFlightSlots.size).toBe(1)

    // Once the second monitor finishes rendering and releases its reference,
    // Electron fires allReferencesReleased and the GPU slot releases exactly once.
    expect(releaseSecondMonitorRef).not.toBeNull()
    releaseSecondMonitorRef!()
    await flushMicrotasks()
    expect(posted).toEqual([{ type: 'release', openGeneration: 1, slot: 2, generation: 7 }])
    expect(state.inFlightSlots.size).toBe(0)
  })

  it('releases GPU slot immediately and exactly once when importSharedTexture itself throws', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    importBehavior = () => {
      throw new Error('IOSurface import failed')
    }

    const { host, state, posted, getOnSendErrors } = makeHostAndState()
    deliverProgramFrame(host, state, {
      viewportKey: 'program',
      openGeneration: 1,
      slot: 1,
      generation: 5,
      n: 12,
      tick: 1,
      revision: 3,
      request: 4,
    })

    await flushMicrotasks()
    expect(importedRecords).toHaveLength(0)
    expect(host.framesSendErrors).toBe(1)
    expect(getOnSendErrors()).toBe(1)
    expect(posted).toEqual([{ type: 'release', openGeneration: 1, slot: 1, generation: 5 }])
    expect(state.inFlightSlots.size).toBe(0)
  })

  it('releases imported handle and frees GPU slot exactly once when both primary and second-monitor sends reject', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    importBehavior = (options) =>
      createFakeImported({ ...options, fireAllReleasedAsync: true }).record
    sendBehavior = (frame) =>
      Promise.reject(new Error(frame === primaryFrame ? 'primary closed' : 'transmit closed'))

    const { host, state, posted, getOnSendErrors } = makeHostAndState()
    deliverProgramFrame(host, state, {
      viewportKey: 'program',
      openGeneration: 1,
      slot: 3,
      generation: 9,
      n: 12,
      tick: 1,
      revision: 3,
      request: 4,
    })

    await flushMicrotasks()
    expect(importedRecords).toHaveLength(2)
    expect(importedRecords[0]!.releaseCalls).toBe(1)
    expect(importedRecords[1]!.releaseCalls).toBe(1)
    expect(importedRecords[0]!.allReleasedCount).toBe(1)
    expect(importedRecords[1]!.allReleasedCount).toBe(1)
    expect(host.framesSendErrors).toBe(1)
    expect(getOnSendErrors()).toBe(1)
    expect(posted).toEqual([{ type: 'release', openGeneration: 1, slot: 3, generation: 9 }])
    expect(state.inFlightSlots.size).toBe(0)

    // Guard against duplicate allReferencesReleased callbacks on either handle.
    importedRecords[0]!.allReferencesReleased?.()
    importedRecords[1]!.allReferencesReleased?.()
    expect(posted).toHaveLength(1)
  })

  it('releases slot cleanly if both sends reject and imported.release throws', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    importBehavior = (options) =>
      createFakeImported({ ...options, releaseThrows: true }).record
    sendBehavior = () => Promise.reject(new Error('consumer gone'))

    const { host, state, posted } = makeHostAndState()
    deliverProgramFrame(host, state, {
      viewportKey: 'program',
      openGeneration: 1,
      slot: 0,
      generation: 4,
      n: 12,
      tick: 1,
      revision: 3,
      request: 4,
    })

    await flushMicrotasks()
    expect(importedRecords).toHaveLength(2)
    expect(importedRecords[0]!.releaseCalls).toBe(1)
    expect(importedRecords[1]!.releaseCalls).toBe(1)
    expect(posted).toEqual([{ type: 'release', openGeneration: 1, slot: 0, generation: 4 }])
    expect(state.inFlightSlots.size).toBe(0)
  })

  it('normal dual-consumer delivery releases GPU slot once after both consumers drop their refs', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    const consumerReleases = new Map<string, () => void>()
    sendBehavior = (_frame, _record, tags, acquireConsumerRef) => {
      const key = String(tags.viewportKey)
      consumerReleases.set(key, acquireConsumerRef(key))
      return Promise.resolve()
    }

    const { host, state, posted } = makeHostAndState()
    deliverProgramFrame(host, state, {
      viewportKey: 'program',
      openGeneration: 1,
      slot: 0,
      generation: 2,
      n: 12,
      tick: 1,
      revision: 3,
      request: 4,
    })

    await flushMicrotasks()
    expect(importedRecords).toHaveLength(2)
    expect(importedRecords[0]!.allReferencesReleased).not.toBe(importedRecords[1]!.allReferencesReleased)
    expect(importedRecords[0]!.releaseCalls).toBe(1)
    expect(importedRecords[1]!.releaseCalls).toBe(1)
    expect(posted).toHaveLength(0)
    expect(state.inFlightSlots.size).toBe(1)

    consumerReleases.get('program')!()
    await flushMicrotasks()
    expect(posted).toHaveLength(0)
    expect(state.inFlightSlots.size).toBe(1)

    consumerReleases.get('second-monitor')!()
    await flushMicrotasks()
    expect(posted).toEqual([{ type: 'release', openGeneration: 1, slot: 0, generation: 2 }])
    expect(state.inFlightSlots.size).toBe(0)
  })

  it('isolates second-monitor failure when primary succeeds and waits for primary ref release', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    let releasePrimary: (() => void) | null = null
    sendBehavior = (frame, _record, _tags, acquireConsumerRef) => {
      if (frame === secondMonitorFrame) {
        return Promise.reject(new Error('second monitor closed'))
      }
      releasePrimary = acquireConsumerRef('program')
      return Promise.resolve()
    }

    let releasedCount = 0
    await sendEngineFrame(primaryFrame, makeFrameHandle(), () => {
      releasedCount += 1
    })

    expect(importedRecords).toHaveLength(2)
    expect(importedRecords[0]!.releaseCalls).toBe(1)
    expect(importedRecords[1]!.releaseCalls).toBe(1)
    expect(releasedCount).toBe(0)

    releasePrimary!()
    expect(releasedCount).toBe(1)
  })

  it('releases scope slot immediately on import failure and waits for allReferencesReleased after import', async () => {
    importBehavior = () => {
      throw new Error('scope import failed')
    }
    const { host, state, posted } = makeHostAndState()
    deliverScopeFrame(host, state, {
      openGeneration: 1,
      mode: 'parade',
      slot: 0,
      generation: 3,
    })
    await flushMicrotasks()
    expect(posted).toEqual([{ type: 'releaseScope', openGeneration: 1, slot: 0, generation: 3 }])
    expect(state.scopeSlotsOut.size).toBe(0)

    posted.length = 0
    importBehavior = (options) =>
      createFakeImported({ ...options, fireAllReleasedAsync: true }).record
    sendBehavior = () => Promise.reject(new Error('scope renderer reloading'))
    deliverScopeFrame(host, state, {
      openGeneration: 1,
      mode: 'parade',
      slot: 1,
      generation: 4,
    })
    await flushMicrotasks()
    expect(posted).toEqual([{ type: 'releaseScope', openGeneration: 1, slot: 1, generation: 4 }])
    expect(state.scopeSlotsOut.size).toBe(0)
  })

  it('wakes waitForInFlightSlotsDrain as soon as Chromium releases the final in-flight slot', async () => {
    let releaseConsumer: (() => void) | null = null
    sendBehavior = (_frame, _record, _tags, acquireConsumerRef) => {
      releaseConsumer = acquireConsumerRef('program')
      return Promise.resolve()
    }
    const { host, state, posted } = makeHostAndState()
    deliverProgramFrame(host, state, {
      viewportKey: 'program',
      openGeneration: 1,
      slot: 0,
      generation: 5,
      n: 20,
      tick: 1,
      revision: 1,
      request: 4,
    })
    await flushMicrotasks()
    expect(state.inFlightSlots.size).toBe(1)

    let drained = false
    const drainPromise = waitForInFlightSlotsDrain(state, 5000).then(() => {
      drained = true
    })
    await flushMicrotasks()
    expect(drained).toBe(false)

    releaseConsumer!()
    await drainPromise
    expect(drained).toBe(true)
    expect(state.inFlightSlots.size).toBe(0)
    expect(posted).toEqual([{ type: 'release', openGeneration: 1, slot: 0, generation: 5 }])
  })

  it('stops sequentially on primary import failure without importing second-monitor textures and throws SharedTextureDeliveryError', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    let callCount = 0
    importBehavior = (options) => {
      callCount += 1
      if (callCount === 1) {
        throw new Error('primary IOSurface import failed')
      }
      // If the implementation ever kept importing after primary failure, this async
      // handle would leak or race with immediate slot release.
      return createFakeImported({ ...options, fireAllReleasedAsync: true }).record
    }

    let releasedCount = 0
    let caught: unknown = null
    try {
      await sendEngineFrame(primaryFrame, makeFrameHandle(), () => {
        releasedCount += 1
      })
    } catch (err) {
      caught = err
    }

    expect(callCount).toBe(1)
    expect(vi.mocked(sharedTexture.importSharedTexture)).toHaveBeenCalledTimes(1)
    expect(importedRecords).toHaveLength(0)
    expect(releasedCount).toBe(1)
    expect(caught).toBeInstanceOf(Error)
    expect((caught as Error).name).toBe('SharedTextureDeliveryError')
    expect((caught as { sharedTextureImported?: unknown }).sharedTextureImported).toBe(true)
  })

  it('isolates second-monitor import failure while keeping primary delivery and refcount intact', async () => {
    setSecondMonitorFrameTarget(() => secondMonitorFrame)
    let callCount = 0
    importBehavior = (options) => {
      callCount += 1
      if (callCount === 2) {
        throw new Error('second monitor import failed')
      }
      return createFakeImported(options).record
    }
    let releasePrimary: (() => void) | null = null
    sendBehavior = (_frame, _record, _tags, acquireConsumerRef) => {
      releasePrimary = acquireConsumerRef('program')
      return Promise.resolve()
    }

    let releasedCount = 0
    await sendEngineFrame(primaryFrame, makeFrameHandle(), () => {
      releasedCount += 1
    })

    expect(callCount).toBe(2)
    expect(importedRecords).toHaveLength(1)
    expect(importedRecords[0]!.releaseCalls).toBe(1)
    expect(releasedCount).toBe(0)

    expect(releasePrimary).not.toBeNull()
    releasePrimary!()
    expect(releasedCount).toBe(1)
  })
})
