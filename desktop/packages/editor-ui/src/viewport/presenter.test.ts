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

  const device = {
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
    waitForReady,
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
    expect(h.closedPictures).toEqual([1, 2])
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
