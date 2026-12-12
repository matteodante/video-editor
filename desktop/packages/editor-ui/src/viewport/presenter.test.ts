import { beforeEach, describe, expect, it, vi } from 'vitest'
import { presenterMain, type FromPresenter, type PresenterScope, type ToPresenter } from './presenter'
import { resizeScopeCanvasWithRetention } from './ScopeViewport'

function ensureWebGpuGlobals() {
  const g = globalThis as unknown as {
    GPUTextureUsage?: Record<string, number>
    GPUMapMode?: Record<string, number>
    GPUBufferUsage?: Record<string, number>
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
  g.GPUBufferUsage ??= {
    MAP_READ: 1,
    COPY_DST: 8,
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

  let fillReadback: (bytes: ArrayBuffer) => void = () => {}
  const makeBuffer = (size: number) => {
    const bytes = new ArrayBuffer(size)
    return {
      mapAsync: vi.fn(async () => fillReadback(bytes)),
      getMappedRange: () => bytes,
      unmap: vi.fn(),
      destroy: vi.fn(),
    }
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
    createBuffer: vi.fn((desc: { size: number }) => makeBuffer(desc.size)),
    createCommandEncoder: vi.fn(() => ({
      copyTextureToBuffer: vi.fn(),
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
    configure: context.configure,
    createTexture: device.createTexture,
    setReadback: (fill: (bytes: ArrayBuffer) => void) => {
      fillReadback = fill
    },
  }
}

describe('presenterMain', () => {
  beforeEach(() => {
    ensureWebGpuGlobals()
  })

  it('shows extended-range frames on an rgba16float canvas with extended tone mapping and captures their floats', async () => {
    const h = createMockPresenterHarness()
    h.send({
      type: 'init',
      canvas: h.canvas as unknown as OffscreenCanvas,
      info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 },
      hdr: true,
    })
    await h.waitForReady()
    expect(h.configure).toHaveBeenCalledWith(
      expect.objectContaining({ format: 'rgba16float', colorSpace: 'srgb', toneMapping: { mode: 'extended' } }),
    )
    h.send({ type: 'frame', n: 0, tick: 0, revision: 1, request: 1, picture: h.makePicture(0), arrivedAbs: 1010 })
    expect(h.createTexture).toHaveBeenCalledWith(expect.objectContaining({ format: 'rgba16float' }))

    // The first texel holds half floats 2.0, 0.5 and -0.25: above SDR white, mid, and a negative (out of BT.709) red.
    h.setReadback((bytes) => new Uint16Array(bytes).set([0x4000, 0x3800, 0xb400, 0x3c00]))
    h.send({ type: 'capture', id: 7, extended: true })
    for (let i = 0; i < 10 && !h.posted.some((m) => m.type === 'captured'); i += 1) await Promise.resolve()
    const captured = h.posted.find((m) => m.type === 'captured')
    if (captured?.type !== 'captured' || !captured.image) throw new Error('no capture')
    expect(Array.from(captured.image.extended?.slice(0, 3) ?? [])).toEqual([2, 0.5, -0.25])
    expect(Array.from(captured.image.data.slice(0, 4))).toEqual([255, 128, 0, 255])
  })

  it('keeps the preferred canvas format and default tone mapping for SDR frames', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 2 } })
    await h.waitForReady()
    const configured = h.configure.mock.calls[0]?.[0] as Record<string, unknown>
    expect(configured.format).toBe('bgra8unorm')
    expect(configured).not.toHaveProperty('toneMapping')
    expect(configured).not.toHaveProperty('colorSpace')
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

    h.send({ type: 'playing', value: false })
    expect(h.closedPictures).toEqual([1])

    h.send({
      type: 'frame',
      n: 42,
      tick: 0,
      revision: 1,
      request: 2,
      picture: h.makePicture(2),
      arrivedAbs: 1020,
    })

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

  it('drops out-of-order older revisions in the same request while accepting monotonic playback updates', async () => {
    const h = createMockPresenterHarness()
    h.send({ type: 'init', canvas: h.canvas as unknown as OffscreenCanvas, info: { frames: 100, rate: { num: 30, den: 1 }, preroll: 1 } })
    await h.waitForReady()

    h.send({ type: 'frame', n: 10, tick: 0, revision: 5, request: 1, picture: h.makePicture(10), arrivedAbs: 1000 })
    h.send({ type: 'frame', n: 10, tick: 0, revision: 4, request: 1, picture: h.makePicture(11), arrivedAbs: 1010 })
    h.send({ type: 'frame', n: 10, tick: 0, revision: 6, request: 1, picture: h.makePicture(12), arrivedAbs: 1020 })

    expect(h.closedPictures).toContain(11)
    expect(h.posted.filter((m) => m.type === 'presented')).toMatchObject([
      { n: 10, revision: 5, request: 1 },
      { n: 10, revision: 6, request: 1 },
    ])

    h.send({ type: 'playing', value: true })
    h.send({ type: 'frame', n: 11, tick: 0, revision: 7, request: 1, picture: h.makePicture(13), arrivedAbs: 1030 })
    h.send({ type: 'frame', n: 12, tick: 1, revision: 8, request: 1, picture: h.makePicture(14), arrivedAbs: 1060 })
    h.flushRaf(1030)
    h.flushRaf(1070)
    expect(h.posted.filter((m) => m.type === 'presented').map((m) => m.revision)).toEqual([5, 6, 7, 8])

    h.send({ type: 'playing', value: false })
    h.send({ type: 'frame', n: 12, tick: 0, revision: 0, request: 2, picture: h.makePicture(15), arrivedAbs: 1100 })
    expect(h.posted.filter((m) => m.type === 'presented').at(-1)).toMatchObject({
      n: 12,
      revision: 0,
      request: 2,
    })

    await h.gpuDone()
    expect(h.closedPictures).toEqual([11, 10, 12, 13, 14, 15])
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

    h.send({ type: 'size', width: 640, height: 360 })
    expect(h.getCanvasResizeCounts()).toEqual({ widthSets: 0, heightSets: 0 })
    expect(h.submittedCalls).toHaveLength(1)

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
    h.flushRaf(66)
    expect(h.posted.some((m) => m.type === 'start' && m.first === 0 && m.request === 1)).toBe(true)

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
    h.flushRaf(99)
    expect(h.posted.some((m) => m.type === 'presented' && m.n === 45)).toBe(true)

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

    h.send({
      type: 'audioClock',
      frame: 18,
      timeSeconds: 18 / 30,
      playing: true,
      atAbs: 1066,
    })
    h.flushRaf(66)
    expect(h.posted.filter((m) => m.type === 'realtimeFallbehind')).toHaveLength(0)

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
