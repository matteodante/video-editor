import { beforeEach, describe, expect, it, vi } from 'vitest'
import { presenterMain, type FromPresenter, type PresenterScope, type ToPresenter } from './presenter'
import { resizeScopeCanvasWithRetention } from './ScopeViewport'

function ensureWebGpuGlobals() {
  const g = globalThis as unknown as {
    GPUTextureUsage?: Record<string, number>
    GPUMapMode?: Record<string, number>
  }
  g.GPUTextureUsage ??= {
    COPY_SRC: 1,
    COPY_DST: 2,
    TEXTURE_BINDING: 4,
    STORAGE_BINDING: 8,
    RENDER_ATTACHMENT: 16,
  }
  g.GPUMapMode ??= {
    READ: 1,
    WRITE: 2,
  }
}

function createMockPresenterHarness() {
  ensureWebGpuGlobals()
  const posted: FromPresenter[] = []
  const closedPictures: number[] = []
  let rafHandle = 1
  const rafCallbacks = new Map<number, (time: number) => void>()

  const createdTextures: Array<{ width: number; height: number; destroyed: boolean }> = []
  const submittedCalls: number[] = []
  /** The GPU's answers to onSubmittedWorkDone, given when the test says the GPU has run the work. */
  const workDone: Array<() => void> = []

  const makeView = () => ({})
  const makeTexture = (width: number, height: number) => {
    const tex = {
      width,
      height,
      destroyed: false,
      createView: makeView,
      destroy() {
        this.destroyed = true
      },
    }
    createdTextures.push(tex)
    return tex
  }

  let loseDevice: (info: { reason: string; message: string }) => void = () => {}
  const device = {
    lost: new Promise<{ reason: string; message: string }>((resolve) => {
      loseDevice = resolve
    }),
    addEventListener: vi.fn(),
    createShaderModule: vi.fn(() => ({})),
    createRenderPipeline: vi.fn(() => ({ getBindGroupLayout: () => ({}) })),
    createSampler: vi.fn(() => ({})),
    importExternalTexture: vi.fn(() => ({})),
    createBindGroup: vi.fn(() => ({})),
    createTexture: vi.fn((desc: { size: [number, number] }) => makeTexture(desc.size[0], desc.size[1])),
    createCommandEncoder: vi.fn(() => ({
      beginRenderPass: () => ({
        setPipeline: vi.fn(),
        setBindGroup: vi.fn(),
        draw: vi.fn(),
        end: vi.fn(),
      }),
      copyTextureToTexture: vi.fn(),
      finish: vi.fn(() => ({})),
    })),
    queue: {
      submit: vi.fn(() => {
        submittedCalls.push(1)
      }),
      onSubmittedWorkDone: () => new Promise<undefined>((resolve) => workDone.push(() => resolve(undefined))),
    },
    destroy: vi.fn(),
  }

  const context = {
    configure: vi.fn(),
    getCurrentTexture: vi.fn(() => makeTexture(canvas.width, canvas.height)),
  }

  let canvasWidthSetCount = 0
  let canvasHeightSetCount = 0
  let backingW = 640
  let backingH = 360
  const canvas = {
    get width() {
      return backingW
    },
    set width(v: number) {
      canvasWidthSetCount += 1
      backingW = v
    },
    get height() {
      return backingH
    },
    set height(v: number) {
      canvasHeightSetCount += 1
      backingH = v
    },
    getContext: vi.fn(() => context),
  }

  const scope: PresenterScope = {
    onmessage: null,
    postMessage: (msg) => {
      posted.push(msg)
    },
    requestAnimationFrame: (cb) => {
      const id = rafHandle++
      rafCallbacks.set(id, cb)
      return id
    },
    cancelAnimationFrame: (id) => {
      rafCallbacks.delete(id)
    },
    performance: { timeOrigin: 1000, now: () => 50 } as Performance,
    navigator: {
      gpu: {
        requestAdapter: async () => ({
          requestDevice: async () => device,
        }),
        getPreferredCanvasFormat: () => 'bgra8unorm',
      } as unknown as GPU,
    },
  }

  presenterMain(scope)

  const send = (data: ToPresenter) => {
    scope.onmessage?.({ data } as MessageEvent<ToPresenter>)
  }

  const makePicture = (id: number) =>
    ({
      close: () => closedPictures.push(id),
    }) as unknown as VideoFrame

  const flushRaf = (time = 66) => {
    const entries = [...rafCallbacks.entries()]
    rafCallbacks.clear()
    for (const [, cb] of entries) cb(time)
  }

  /** The GPU runs everything submitted so far; the presenter's answers settle before this returns. */
  const gpuDone = async () => {
    for (const resolve of workDone.splice(0)) resolve()
    for (let i = 0; i < 5; i += 1) await Promise.resolve()
  }

  const waitForReady = async () => {
    for (let i = 0; i < 10; i += 1) {
      if (posted.some((m) => m.type === 'ready' || m.type === 'error')) break
      await Promise.resolve()
    }
  }

  return {
    scope,
    canvas,
    posted,
    closedPictures,
    submittedCalls,
    getCanvasResizeCounts: () => ({ widthSets: canvasWidthSetCount, heightSets: canvasHeightSetCount }),
    send,
    makePicture,
    flushRaf,
    gpuDone,
    waitForReady,
    loseDevice: (info: { reason: string; message: string }) => loseDevice(info),
    importExternalTexture: device.importExternalTexture,
  }
}

describe('presenterMain', () => {
  beforeEach(() => {
    ensureWebGpuGlobals()
  })

  it('draws still frames after synchronous playing=false without dropping them in empty(false)', async () => {
    const h = createMockPresenterHarness()
    h.send({
      type: 'init',
      canvas: h.canvas as unknown as OffscreenCanvas,
      info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 },
    })
    await h.waitForReady()

    expect(h.posted.some((m) => m.type === 'ready')).toBe(true)

    // Enter playback and buffer one play frame (not enough for preroll=2).
    h.send({ type: 'playing', value: true })
    h.send({
      type: 'frame',
      n: 10,
      tick: 0,
      revision: 1,
      request: 1,
      picture: h.makePicture(1),
      arrivedAbs: 1010,
    })

    // Synchronous pause sets playing=false and empties queued play frames immediately.
    h.send({ type: 'playing', value: false })
    expect(h.closedPictures).toEqual([1])

    // A fast still LRU hit from seek(42) arrives immediately (even before the next rAF).
    h.send({
      type: 'frame',
      n: 42,
      tick: 0,
      revision: 1,
      request: 2,
      picture: h.makePicture(2),
      arrivedAbs: 1020,
    })

    // Next rAF tick must NOT drop frame 42; it was already presented immediately.
    h.flushRaf(100)
    const presented = h.posted.filter((m) => m.type === 'presented')
    expect(presented).toHaveLength(1)
    expect(presented[0]).toMatchObject({ type: 'presented', n: 42, request: 2 })
    await h.gpuDone()
    expect(h.closedPictures).toEqual([1, 2])
  })

  it('gives a drawn picture back only once the GPU has run the draw that samples it', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 } })
    await h.waitForReady()

    h.send({ type: 'frame', n: 4, tick: 0, revision: 1, request: 1, picture: h.makePicture(4), arrivedAbs: 1010 })
    expect(h.submittedCalls).toHaveLength(1)
    expect(h.closedPictures).toEqual([])
    await h.gpuDone()
    expect(h.closedPictures).toEqual([4])
  })

  it('skips a picture Chromium cannot import, gives it back, and draws the next one', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 } })
    await h.waitForReady()

    // a frame that reached the page after Electron's send of it timed out
    h.importExternalTexture.mockImplementationOnce(() => {
      throw new Error("Failed to execute 'importExternalTexture' on 'GPUDevice': Failed to import texture from video")
    })
    h.send({ type: 'frame', n: 4, tick: 0, revision: 1, request: 1, picture: h.makePicture(4), arrivedAbs: 1010 })
    expect(h.closedPictures).toEqual([4])
    expect(h.submittedCalls).toHaveLength(0)
    expect(h.posted).toContainEqual({ type: 'skipped', n: 4 })
    expect(h.posted.some((m) => m.type === 'presented')).toBe(false)

    h.send({ type: 'frame', n: 5, tick: 0, revision: 1, request: 2, picture: h.makePicture(5), arrivedAbs: 1020 })
    expect(h.posted.filter((m) => m.type === 'presented')).toMatchObject([{ n: 5, request: 2 }])
    await h.gpuDone()
    expect(h.closedPictures).toEqual([4, 5])
  })

  it('closes only after the GPU has run the draws still sampling a picture', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 } })
    await h.waitForReady()

    h.send({ type: 'frame', n: 4, tick: 0, revision: 1, request: 1, picture: h.makePicture(4), arrivedAbs: 1010 })
    h.send({ type: 'close' })
    expect(h.closedPictures).toEqual([])
    expect(h.posted.some((m) => m.type === 'closed')).toBe(false)
    await h.gpuDone()
    expect(h.closedPictures).toEqual([4])
    expect(h.posted.filter((m) => m.type === 'closed')).toHaveLength(1)
  })

  it('ignores no-op sub-pixel size updates and retains shown frame on real resize', async () => {
    const h = createMockPresenterHarness()
    h.send({
      type: 'init',
      canvas: h.canvas as unknown as OffscreenCanvas,
      info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 },
    })
    await h.waitForReady()

    h.send({
      type: 'frame',
      n: 5,
      tick: 0,
      revision: 1,
      request: 1,
      picture: h.makePicture(5),
      arrivedAbs: 1020,
    })
    expect(h.submittedCalls).toHaveLength(1)

    // Same integer size: must not assign canvas.width/height (which clears canvas) or re-submit.
    h.send({ type: 'size', width: 640, height: 360 })
    expect(h.getCanvasResizeCounts()).toEqual({ widthSets: 0, heightSets: 0 })
    expect(h.submittedCalls).toHaveLength(1)

    // Actual size change: updates canvas dimensions and blits the retained shown texture.
    h.send({ type: 'size', width: 800, height: 450 })
    expect(h.getCanvasResizeCounts()).toEqual({ widthSets: 1, heightSets: 1 })
    expect(h.canvas.width).toBe(800)
    expect(h.canvas.height).toBe(450)
    expect(h.submittedCalls).toHaveLength(2)
  })

  it('converges drift larger than 30 frames and flags non-cached realtime fallbehind once per play request', async () => {
    const h = createMockPresenterHarness()
    h.send({
      type: 'init',
      canvas: h.canvas as unknown as OffscreenCanvas,
      info: { frames: 200, rate: { num: 30, den: 1 }, preroll: 1 },
    })
    await h.waitForReady()

    h.send({ type: 'playing', value: true })
    // Uncached frame at tick 0 when audio clock is already 45 frames ahead (~1.5s) -> beyond old 30-frame cap
    h.send({
      type: 'frame',
      n: 0,
      tick: 0,
      revision: 1,
      request: 1,
      picture: h.makePicture(0),
      arrivedAbs: 1050,
      fromCache: false,
    })
    h.send({
      type: 'frame',
      n: 45,
      tick: 45,
      revision: 1,
      request: 1,
      picture: h.makePicture(45),
      arrivedAbs: 1055,
      fromCache: false,
    })
    // First rAF starts playback at n=0, tick=0
    h.flushRaf(66)
    expect(h.posted.some((m) => m.type === 'start' && m.first === 0 && m.request === 1)).toBe(true)

    // Audio clock is at 1.5s (frame 45) while head queued frame is n=45 due 1500ms after start (errFrames ~ -44)
    h.send({
      type: 'audioClock',
      frame: 45,
      timeSeconds: 1.5,
      playing: true,
      atAbs: 1082,
    })
    h.flushRaf(82)

    const fallbehindEvents = h.posted.filter((m) => m.type === 'realtimeFallbehind')
    expect(fallbehindEvents).toHaveLength(1)
    expect(fallbehindEvents[0]).toMatchObject({ type: 'realtimeFallbehind', request: 1 })
    // Drift >30 must pull `start` backward enough for frame 45 to catch up and present cleanly
    h.flushRaf(99)
    expect(h.posted.some((m) => m.type === 'presented' && m.n === 45)).toBe(true)

    // Cached frames (`fromCache: true`) must NOT emit realtimeFallbehind
    h.posted.length = 0
    h.send({
      type: 'frame',
      n: 0,
      tick: 0,
      revision: 1,
      request: 2,
      picture: h.makePicture(100),
      arrivedAbs: 1110,
      fromCache: true,
    })
    h.send({
      type: 'frame',
      n: 1,
      tick: 1,
      revision: 1,
      request: 2,
      picture: h.makePicture(101),
      arrivedAbs: 1112,
      fromCache: true,
    })
    h.flushRaf(116)
    h.send({
      type: 'audioClock',
      frame: 40,
      timeSeconds: 40 / 30,
      playing: true,
      atAbs: 1132,
    })
    h.flushRaf(132)
    expect(h.posted.filter((m) => m.type === 'realtimeFallbehind')).toHaveLength(0)
  })

  it('detects real uncached video lag when queue drains or due time shifted', async () => {
    const h = createMockPresenterHarness()
    h.send({
      type: 'init',
      canvas: h.canvas as unknown as OffscreenCanvas,
      info: { frames: 600, rate: { num: 30, den: 1 }, preroll: 1 },
    })
    await h.waitForReady()

    h.send({ type: 'playing', value: true })
    h.send({
      type: 'frame',
      n: 100,
      tick: 0,
      revision: 1,
      request: 5,
      picture: h.makePicture(200),
      arrivedAbs: 1050,
      fromCache: false,
    })
    h.flushRaf(66)
    expect(h.posted.some((m) => m.type === 'presented' && m.n === 100)).toBe(true)

    // Next frame arrives 1000ms later (slow uncached decode); due(tick=1)=99ms so videoFrameAtNow ~ 128,
    // which used to mask the real lag even when audio was already at frame 118.
    h.send({
      type: 'frame',
      n: 101,
      tick: 1,
      revision: 1,
      request: 5,
      picture: h.makePicture(201),
      arrivedAbs: 2050,
      fromCache: false,
    })
    h.send({
      type: 'audioClock',
      frame: 118,
      timeSeconds: 118 / 30,
      playing: true,
      atAbs: 2050,
    })
    h.flushRaf(1066)

    const fallbehind = h.posted.filter((m) => m.type === 'realtimeFallbehind')
    expect(fallbehind).toHaveLength(1)
    expect(fallbehind[0]).toMatchObject({ type: 'realtimeFallbehind', request: 5, audioFrame: 118 })
  })

  it('does not trigger realtimeFallbehind during 2x shuttle or from stale pre-start audioClock', async () => {
    const h = createMockPresenterHarness()
    h.send({
      type: 'init',
      canvas: h.canvas as unknown as OffscreenCanvas,
      info: { frames: 600, rate: { num: 30, den: 1 }, preroll: 1 },
    })
    await h.waitForReady()

    // Stale audioClock sent while paused or before playing must be ignored once playing starts.
    h.send({
      type: 'audioClock',
      frame: 250,
      timeSeconds: 250 / 30,
      playing: true,
      atAbs: 1000,
    })
    h.send({ type: 'rate', rate: 2 })
    h.send({ type: 'playing', value: true })
    h.send({
      type: 'frame',
      n: 0,
      tick: 0,
      revision: 1,
      request: 1,
      picture: h.makePicture(300),
      arrivedAbs: 1005,
      fromCache: false,
    })
    h.flushRaf(33)
    expect(h.posted.some((m) => m.type === 'presented' && m.n === 0)).toBe(true)

    // At 2x shuttle rate, apparent lag against audioClock must NOT emit realtimeFallbehind.
    h.send({
      type: 'audioClock',
      frame: 18,
      timeSeconds: 18 / 30,
      playing: true,
      atAbs: 1066,
    })
    h.flushRaf(66)
    expect(h.posted.filter((m) => m.type === 'realtimeFallbehind')).toHaveLength(0)

    // Changing request clears stale audioClock from previous request and honors dynamic frames updates.
    h.send({ type: 'rate', rate: 1 })
    h.send({ type: 'frames', frames: 20 })
    h.send({
      type: 'audioClock',
      frame: 50,
      timeSeconds: 50 / 30,
      playing: true,
      atAbs: 1080,
    })
    h.send({
      type: 'frame',
      n: 19,
      tick: 0,
      revision: 1,
      request: 2,
      picture: h.makePicture(301),
      arrivedAbs: 1090,
      fromCache: false,
    })
    h.flushRaf(99)
    expect(h.posted.some((m) => m.type === 'presented' && m.n === 19)).toBe(true)
    h.flushRaf(900)
    expect(h.posted.filter((m) => m.type === 'realtimeFallbehind')).toHaveLength(0)
  })
})

describe('presenterMain device loss', () => {
  it('reports a lost device once and gives back every queued picture', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 } })
    await h.waitForReady()
    h.send({ type: 'playing', value: true })
    h.send({ type: 'frame', n: 3, tick: 0, revision: 1, request: 1, picture: h.makePicture(7), arrivedAbs: 1010 })

    h.loseDevice({ reason: 'unknown', message: 'GPU process exited' })
    for (let i = 0; i < 5; i += 1) await Promise.resolve()

    expect(h.posted.filter((m) => m.type === 'lost')).toEqual([{ type: 'lost', reason: 'unknown: GPU process exited' }])
    expect(h.closedPictures).toEqual([7])
  })

  it('says nothing when the device goes because the page closed the presenter', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 } })
    await h.waitForReady()
    h.send({ type: 'close' })
    h.loseDevice({ reason: 'destroyed', message: '' })
    for (let i = 0; i < 5; i += 1) await Promise.resolve()

    expect(h.posted.some((m) => m.type === 'lost')).toBe(false)
  })
})

describe('resizeScopeCanvasWithRetention', () => {
  it('guards identical dimensions and retains drawn pixels across real resizes', () => {
    const drawCalls: Array<{ source: unknown; w: number; h: number }> = []
    let widthSetCount = 0
    let heightSetCount = 0
    let w = 400
    let h = 200
    const mainCtx = {
      drawImage: (source: unknown, _dx: number, _dy: number, dw = w, dh = h) => {
        drawCalls.push({ source, w: dw, h: dh })
      },
    }
    const canvas = {
      get width() {
        return w
      },
      set width(v: number) {
        widthSetCount += 1
        w = v
      },
      get height() {
        return h
      },
      set height(v: number) {
        heightSetCount += 1
        h = v
      },
      getContext: () => mainCtx,
    } as unknown as HTMLCanvasElement

    // Identical backing size: early return, no canvas reset.
    expect(resizeScopeCanvasWithRetention(canvas, 400, 200, true)).toBe(false)
    expect(widthSetCount).toBe(0)
    expect(heightSetCount).toBe(0)
    expect(drawCalls).toHaveLength(0)

    const snapshotCanvas = {
      width: 0,
      height: 0,
      getContext: () => ({
        drawImage: vi.fn(),
      }),
    } as unknown as HTMLCanvasElement

    // Real resize when drawn: snapshots before resize and draws back at new size.
    expect(
      resizeScopeCanvasWithRetention(canvas, 512, 256, true, () => snapshotCanvas),
    ).toBe(true)
    expect(widthSetCount).toBe(1)
    expect(heightSetCount).toBe(1)
    expect(snapshotCanvas.width).toBe(400)
    expect(snapshotCanvas.height).toBe(200)
    expect(drawCalls).toEqual([{ source: snapshotCanvas, w: 512, h: 256 }])
  })
})
