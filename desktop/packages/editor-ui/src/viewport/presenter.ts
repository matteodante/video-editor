export type ToPresenter =
  | {
      type: 'init'
      canvas: OffscreenCanvas
      info: { frames: number; rate: { num: number; den: number }; preroll: number }
      /** Extended-range frames: an `rgba16float` canvas with extended tone mapping shows values above SDR white. */
      hdr?: boolean
    }
  | { type: 'frame'; n: number; tick: number; revision: number; request: number; picture: VideoFrame; arrivedAbs: number; fromCache?: boolean }
  | { type: 'playing'; value: boolean }
  | { type: 'rate'; rate: number }
  | { type: 'frames'; frames: number }
  | { type: 'audioClock'; frame: number; timeSeconds: number; playing: boolean; atAbs: number }
  | { type: 'size'; width: number; height: number }
  | { type: 'capture'; id: number; extended?: boolean }
  /** Reports the next fall-behind of the same play request again. */
  | { type: 'rearmFallbehind'; request: number }
  | { type: 'close' }

export type FromPresenter =
  | { type: 'ready' }
  | { type: 'presented'; n: number; revision: number; request: number; atAbs: number; atRawAbs: number; dueAbs: number; arrivedAbs: number }
  | { type: 'start'; atAbs: number; first: number; request: number }
  | { type: 'realtimeFallbehind'; request: number; frame: number; audioFrame: number; errFrames: number }
  | { type: 'skipped'; n: number }
  | { type: 'refit'; atAbs: number }
  | { type: 'error'; message: string }
  | { type: 'diag'; event: string; level?: 'info' | 'warn' | 'error'; data?: Record<string, unknown> }
  | {
      type: 'captured'
      id: number
      image: {
        width: number
        height: number
        /** RGBA bytes; an extended-range canvas is clamped to SDR white. */
        data: Uint8ClampedArray
        /** RGB floats of an extended-range canvas (extended sRGB, SDR white at 1.0), when the capture asked for them. */
        extended?: Float32Array
      } | null
    }
  | { type: 'closed' }
  | { type: 'lost'; reason: string }

export interface PresenterScope {
  onmessage: ((event: MessageEvent<ToPresenter>) => void) | null
  postMessage(message: FromPresenter, transfer?: Transferable[]): void
  requestAnimationFrame(callback: (time: number) => void): number
  cancelAnimationFrame(handle: number): void
  performance: Performance
  navigator: { gpu: GPU }
}

export function presenterMain(scope: PresenterScope): void {
  const FIT_WINDOW = 240
  const FIT_MIN = 15
  const SHADER = `
@group(0) @binding(0) var picture: texture_external;
@group(0) @binding(1) var linearSampler: sampler;
struct Out { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) index: u32) -> Out {
  let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
  var out: Out;
  out.position = vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
  out.uv = vec2f(corner.x, 1.0 - corner.y);
  return out;
}
@fragment fn fs(input: Out) -> @location(0) vec4f {
  return textureSampleBaseClampToEdge(picture, linearSampler, input.uv);
}`
  const BLIT_SHADER = `
@group(0) @binding(0) var picture2d: texture_2d<f32>;
@group(0) @binding(1) var linearSampler: sampler;
struct Out { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) index: u32) -> Out {
  let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
  var out: Out;
  out.position = vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
  out.uv = vec2f(corner.x, 1.0 - corner.y);
  return out;
}
@fragment fn fs(input: Out) -> @location(0) vec4f {
  return textureSample(picture2d, linearSampler, input.uv);
}`
  const abs = (t: number) => scope.performance.timeOrigin + t
  const post = (message: FromPresenter, transfer?: Transferable[]) => scope.postMessage(message, transfer)

  const vsyncGrid = () => {
    let first: number | null = null
    let a = 0
    let b = 1000 / 60
    let previous: number | null = null
    let intervals: number[] = []
    let samples: { k: number; t: number }[] = []
    let sk = 0
    let st = 0
    let skk = 0
    let skt = 0
    const reset = (time: number) => {
      first = time
      a = 0
      previous = null
      intervals = []
      samples = []
      sk = st = skk = skt = 0
    }
    return {
      take(time: number): { k: number; refit: boolean } {
        if (first === null) first = time
        let since = time - first
        let k = Math.round((since - a) / b)
        let refit = false
        if (samples.length >= FIT_MIN && Math.abs(since - (a + b * k)) > b / 4) {
          reset(time)
          since = 0
          k = 0
          refit = true
        }
        if (previous !== null && intervals.length < FIT_MIN) {
          intervals.push(time - previous)
          const sorted = [...intervals].sort((x, y) => x - y)
          b = sorted[Math.floor(sorted.length / 2)] ?? b
        }
        previous = time
        samples.push({ k, t: since })
        sk += k
        st += since
        skk += k * k
        skt += k * since
        if (samples.length > FIT_WINDOW) {
          const old = samples.shift()!
          sk -= old.k
          st -= old.t
          skk -= old.k * old.k
          skt -= old.k * old.t
        }
        const count = samples.length
        const spread = count * skk - sk * sk
        if (count >= FIT_MIN && spread > 0) {
          b = (count * skt - sk * st) / spread
          a = (st - b * sk) / count
        }
        return { k, refit }
      },
      at: (k: number) => (first ?? 0) + a + b * k,
      vsyncOf: (time: number) => Math.round((time - (first ?? 0) - a) / b),
    }
  }

  interface Queued {
    n: number
    tick: number
    revision: number
    picture: VideoFrame
    arrivedAbs: number
    fromCache: boolean
  }

  const CLOSE_WAIT_MS = 1000
  let closed = false
  let playing = false
  let animation = 0
  const queue: Queued[] = []
  const drawing = new Set<VideoFrame>()
  let request = -1
  let latestRevision = -1
  const early: ToPresenter[] = []
  let take: ((message: ToPresenter) => void) | null = null

  scope.onmessage = (event) => {
    const message = event.data
    if (message.type === 'close') {
      if (take) {
        take(message)
      } else if (!closed) {
        closed = true
        for (const queued of early.splice(0)) {
          if (queued.type === 'frame') queued.picture.close()
          else if (queued.type === 'capture') post({ type: 'captured', id: queued.id, image: null })
        }
        post({ type: 'closed' })
      }
    } else if (message.type === 'init') {
      if (closed) return
      void init(message).catch((error: unknown) => {
        if (closed) return
        post({ type: 'error', message: String(error instanceof Error ? error.stack : error) })
      })
    } else if (take) {
      take(message)
    } else if (closed) {
      if (message.type === 'frame') message.picture.close()
      else if (message.type === 'capture') post({ type: 'captured', id: message.id, image: null })
    } else {
      early.push(message)
    }
  }

  async function init({ canvas, info, hdr = false }: Extract<ToPresenter, { type: 'init' }>) {
    const adapter = await scope.navigator.gpu.requestAdapter({ powerPreference: 'high-performance' })
    if (closed) return
    if (!adapter) throw new Error('no WebGPU adapter in the viewport worker')
    const device = await adapter.requestDevice()
    if (closed) {
      device.destroy()
      return
    }
    device.addEventListener('uncapturederror', (event) => post({ type: 'error', message: String((event as GPUUncapturedErrorEvent).error.message) }))
    void device.lost.then((lost) => {
      if (closed) return
      closed = true
      scope.cancelAnimationFrame(animation)
      for (const queued of queue.splice(0)) queued.picture.close()
      for (const picture of drawing) picture.close()
      drawing.clear()
      post({ type: 'lost', reason: `${lost.reason}: ${lost.message}` })
    })
    const context = canvas.getContext('webgpu')
    if (!context) throw new Error('no WebGPU context on the viewport canvas')
    const format: GPUTextureFormat = hdr ? 'rgba16float' : scope.navigator.gpu.getPreferredCanvasFormat()
    context.configure({
      device,
      format,
      alphaMode: 'opaque',
      usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_DST,
      ...(hdr ? { colorSpace: 'srgb', toneMapping: { mode: 'extended' } } : {}),
    })
    const module = device.createShaderModule({ code: SHADER })
    const pipeline = device.createRenderPipeline({
      layout: 'auto',
      vertex: { module, entryPoint: 'vs' },
      fragment: { module, entryPoint: 'fs', targets: [{ format }] },
    })
    const blitModule = device.createShaderModule({ code: BLIT_SHADER })
    const blitPipeline = device.createRenderPipeline({
      layout: 'auto',
      vertex: { module: blitModule, entryPoint: 'vs' },
      fragment: { module: blitModule, entryPoint: 'fs', targets: [{ format }] },
    })
    const sampler = device.createSampler({ magFilter: 'linear', minFilter: 'linear' })
    let shown: GPUTexture | null = null
    const target = () => {
      if (!shown || shown.width !== canvas.width || shown.height !== canvas.height) {
        shown?.destroy()
        shown = device.createTexture({
          size: [canvas.width, canvas.height],
          format,
          usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC | GPUTextureUsage.TEXTURE_BINDING,
        })
      }
      return shown
    }
    const blitShown = () => {
      if (!shown || closed) return
      const group = device.createBindGroup({
        layout: blitPipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: shown.createView() },
          { binding: 1, resource: sampler },
        ],
      })
      const encoder = device.createCommandEncoder()
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: context.getCurrentTexture().createView(), loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 1] }],
      })
      pass.setPipeline(blitPipeline)
      pass.setBindGroup(0, group)
      pass.draw(3)
      pass.end()
      device.queue.submit([encoder.finish()])
    }
    const draw = (picture: VideoFrame): boolean => {
      let external: GPUExternalTexture
      try {
        external = device.importExternalTexture({ source: picture })
      } catch (error) {
        picture.close()
        post({ type: 'diag', event: 'import_failed', level: 'warn', data: { message: error instanceof Error ? error.message : String(error) } })
        return false
      }
      const group = device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: external },
          { binding: 1, resource: sampler },
        ],
      })
      const encoder = device.createCommandEncoder()
      const kept = target()
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: kept.createView(), loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 1] }],
      })
      pass.setPipeline(pipeline)
      pass.setBindGroup(0, group)
      pass.draw(3)
      pass.end()
      encoder.copyTextureToTexture({ texture: kept }, { texture: context.getCurrentTexture() }, [kept.width, kept.height])
      device.queue.submit([encoder.finish()])
      drawing.add(picture)
      const done = () => {
        if (drawing.delete(picture)) picture.close()
      }
      device.queue.onSubmittedWorkDone().then(done, done)
      return true
    }
    const half = (bits: number) => {
      const exponent = (bits >> 10) & 0x1f
      const fraction = bits & 0x3ff
      const magnitude =
        exponent === 0 ? fraction * 2 ** -24 : exponent === 31 ? Infinity : (1 + fraction / 1024) * 2 ** (exponent - 15)
      return bits & 0x8000 ? -magnitude : magnitude
    }
    const capture = async (id: number, wantExtended: boolean) => {
      const texture = shown
      if (!texture || closed) return post({ type: 'captured', id, image: null })
      const { width: w, height: h } = texture
      const texel = hdr ? 8 : 4
      const bytesPerRow = Math.ceil((w * texel) / 256) * 256
      let buffer: GPUBuffer | null = null
      let isMapped = false
      try {
        buffer = device.createBuffer({ size: bytesPerRow * h, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ })
        const encoder = device.createCommandEncoder()
        encoder.copyTextureToBuffer({ texture }, { buffer, bytesPerRow }, [w, h])
        device.queue.submit([encoder.finish()])
        await buffer.mapAsync(GPUMapMode.READ)
        isMapped = true
        if (closed) {
          post({ type: 'captured', id, image: null })
          return
        }
        const mapped = buffer.getMappedRange()
        const data = new Uint8ClampedArray(w * h * 4)
        let extended: Float32Array | undefined
        if (hdr) {
          const source = new Uint16Array(mapped)
          const rowHalves = bytesPerRow / 2
          if (wantExtended) extended = new Float32Array(w * h * 3)
          for (let y = 0; y < h; y++) {
            for (let x = 0; x < w; x++) {
              const i = y * rowHalves + x * 4
              const o = y * w + x
              for (let c = 0; c < 3; c++) {
                const value = half(source[i + c] ?? 0)
                data[o * 4 + c] = Math.round(Math.min(1, Math.max(0, value)) * 255)
                if (extended) extended[o * 3 + c] = value
              }
              data[o * 4 + 3] = 255
            }
          }
        } else {
          const source = new Uint8Array(mapped)
          const bgra = format === 'bgra8unorm'
          for (let y = 0; y < h; y++) {
            for (let x = 0; x < w; x++) {
              const i = y * bytesPerRow + x * 4
              const o = (y * w + x) * 4
              data[o] = source[i + (bgra ? 2 : 0)] ?? 0
              data[o + 1] = source[i + 1] ?? 0
              data[o + 2] = source[i + (bgra ? 0 : 2)] ?? 0
              data[o + 3] = 255
            }
          }
        }
        buffer.unmap()
        isMapped = false
        buffer.destroy()
        buffer = null
        post(
          { type: 'captured', id, image: { width: w, height: h, data, ...(extended ? { extended } : {}) } },
          extended ? [data.buffer, extended.buffer] : [data.buffer],
        )
      } catch {
        post({ type: 'captured', id, image: null })
      } finally {
        if (isMapped && buffer) {
          try {
            buffer.unmap()
          } catch {}
        }
        if (buffer) {
          try {
            buffer.destroy()
          } catch {}
        }
      }
    }
    const empty = (skipped: boolean) => {
      for (const passed of queue.splice(0)) {
        passed.picture.close()
        if (skipped) post({ type: 'skipped', n: passed.n })
      }
    }

    const period = (1000 * info.rate.den) / info.rate.num
    const grid = vsyncGrid()
    let totalFrames = Math.max(0, info.frames)
    let playbackRate = 1
    let start: number | null = null
    let firstTick = 0
    let audioClock: { timeSeconds: number; atLocal: number } | null = null
    let playingSince: number | null = playing ? scope.performance.now() : null
    let lastPresentedN: number | null = null
    let lastPresentedAt: number | null = null
    let lastPresentedFromCache = false
    let fallbehindStreak = 0
    let fallbehindSentForRequest = -1
    let lastDiagAt = 0
    let lastPrerollWarnAt = 0
    let lastStarveWarnAt = 0
    let lastDriftWarnAt = 0
    let staleFrameDrops = 0
    let skippedSinceDiag = 0
    const emitDiag = (event: string, data?: Record<string, unknown>, level?: 'info' | 'warn' | 'error') => {
      post({ type: 'diag', event, level, data })
    }
    const tick = (time: number) => {
      if (closed) return
      const { k, refit } = grid.take(time)
      if (refit) post({ type: 'refit', atAbs: abs(time) })
      const at = grid.at(k)
      if (!playing) {
        start = null
        audioClock = null
        empty(false)
      } else if (playingSince === null) {
        playingSince = time
      }
      const head = queue[0]
      if (playing && start === null) {
        if (head && queue.length >= Math.min(info.preroll, totalFrames - head.n)) {
          start = at
          firstTick = head.tick
          audioClock = null
          fallbehindStreak = 0
          post({ type: 'start', atAbs: abs(start), first: head.n, request })
        } else if (playingSince !== null && time - playingSince > 500 && time - lastPrerollWarnAt >= 1000) {
          lastPrerollWarnAt = time
          emitDiag(
            'preroll_wait',
            {
              elapsedMs: Math.round(time - playingSince),
              queueLen: queue.length,
              preroll: info.preroll,
              frames: totalFrames,
              headN: head?.n ?? null,
              request,
            },
            'warn',
          )
        }
      }
      if (start !== null) {
        const due = (t: number) => (start as number) + (t - firstTick) * period
        const firstQueued = queue[0]
        if (audioClock && time - audioClock.atLocal < 300) {
          const audioNowSeconds =
            audioClock.timeSeconds + ((time - audioClock.atLocal) / 1000) * playbackRate
          const audioFrame = (audioNowSeconds * info.rate.num) / info.rate.den
          let errFrames: number | null = null
          if (firstQueued) {
            const headDue = due(firstQueued.tick)
            const videoFrameAtNow = firstQueued.n + (time - headDue) / period
            errFrames = videoFrameAtNow - audioFrame
            if (errFrames <= -2.0) {
              // Video lags audio: snap immediately on large gaps so playback catches up.
              const gain = errFrames <= -15 ? 1.0 : 0.12
              start += errFrames * period * gain
            } else if (errFrames >= 2.0) {
              // Video leads audio: slew gently and cap per-tick holdback so transient or
              // end-of-track audio offsets can never freeze video for >1s and starve the ring.
              start += Math.min(errFrames * 0.12, 2.0) * period
            }
          }
          const actualVideoFrame = firstQueued ? firstQueued.n : lastPresentedN
          const realLagFrames = actualVideoFrame !== null ? actualVideoFrame - audioFrame : null
          const driftFrames =
            realLagFrames !== null && errFrames !== null
              ? Math.abs(realLagFrames) >= Math.abs(errFrames)
                ? realLagFrames
                : errFrames
              : (realLagFrames ?? errFrames)
          if (driftFrames !== null && Math.abs(driftFrames) >= 5 && time - lastDriftWarnAt >= 500) {
            lastDriftWarnAt = time
            emitDiag(
              'av_drift',
              {
                errFrames: Math.round(driftFrames * 100) / 100,
                realLagFrames: realLagFrames !== null ? Math.round(realLagFrames * 100) / 100 : null,
                exceeds30Cap: Math.abs(driftFrames) >= 30,
                audioFrame: Math.round(audioFrame * 100) / 100,
                actualVideoFrame,
                headN: firstQueued?.n ?? null,
                headTick: firstQueued?.tick ?? null,
                queueLen: queue.length,
                audioAgeMs: Math.round(time - audioClock.atLocal),
              },
              'warn',
            )
          }
          const starvedPastCacheBoundary =
            !firstQueued && lastPresentedAt !== null && time - lastPresentedAt > 400
          const isCacheSource = starvedPastCacheBoundary
            ? false
            : firstQueued
              ? firstQueued.fromCache
              : lastPresentedFromCache
          const fallbehindErr =
            realLagFrames !== null && errFrames !== null
              ? Math.min(realLagFrames, errFrames)
              : (realLagFrames ?? errFrames)
          if (
            playbackRate === 1 &&
            !isCacheSource &&
            request >= 0 &&
            fallbehindSentForRequest !== request &&
            fallbehindErr !== null
          ) {
            if (fallbehindErr <= -6) {
              fallbehindStreak += 1
              if (fallbehindErr <= -10 || fallbehindStreak >= 3) {
                fallbehindSentForRequest = request
                post({
                  type: 'realtimeFallbehind',
                  request,
                  frame: lastPresentedN ?? firstQueued?.n ?? 0,
                  audioFrame: Math.round(audioFrame),
                  errFrames: Math.round(fallbehindErr * 100) / 100,
                })
              }
            } else {
              fallbehindStreak = 0
            }
          }
        }
        let pick = -1
        queue.forEach((queued, i) => {
          if (grid.vsyncOf(due(queued.tick)) <= k) pick = i
        })
        if (pick >= 0) {
          for (const passed of queue.splice(0, pick)) {
            passed.picture.close()
            skippedSinceDiag += 1
            post({ type: 'skipped', n: passed.n })
          }
          const chosen = queue.shift()!
          if (draw(chosen.picture)) {
            lastPresentedN = chosen.n
            lastPresentedAt = time
            lastPresentedFromCache = chosen.fromCache
            post({ type: 'presented', n: chosen.n, revision: chosen.revision, request, atAbs: abs(at), atRawAbs: abs(time), dueAbs: abs(due(chosen.tick)), arrivedAbs: chosen.arrivedAbs })
          } else {
            skippedSinceDiag += 1
            post({ type: 'skipped', n: chosen.n })
          }
        } else if (
          queue.length === 0 &&
          lastPresentedAt !== null &&
          time - lastPresentedAt > 500
        ) {
          if (time - lastStarveWarnAt >= 1000) {
            lastStarveWarnAt = time
            emitDiag(
              'queue_starved',
              {
                sinceLastPresentedMs: Math.round(time - lastPresentedAt),
                lastPresentedN,
                request,
                audioTimeSec: audioClock?.timeSeconds ?? null,
              },
              'warn',
            )
          }
          if (
            playbackRate === 1 &&
            !lastPresentedFromCache &&
            request >= 0 &&
            fallbehindSentForRequest !== request &&
            audioClock !== null &&
            time - lastPresentedAt > 650 &&
            (lastPresentedN ?? 0) + 2 < totalFrames
          ) {
            fallbehindSentForRequest = request
            const audioNowSeconds = audioClock.timeSeconds + (time - audioClock.atLocal) / 1000
            const audioFrame = (audioNowSeconds * info.rate.num) / info.rate.den
            const frame = lastPresentedN ?? 0
            post({
              type: 'realtimeFallbehind',
              request,
              frame,
              audioFrame: Math.round(audioFrame),
              errFrames: Math.round((frame - audioFrame) * 100) / 100,
            })
          }
        }
      }
      if (playing && time - lastDiagAt >= 1000) {
        lastDiagAt = time
        const skipped = skippedSinceDiag
        const staleDrops = staleFrameDrops
        skippedSinceDiag = 0
        staleFrameDrops = 0
        emitDiag('presenter_heartbeat', {
          playing,
          startSet: start !== null,
          queueLen: queue.length,
          request,
          lastPresentedN,
          skippedSinceDiag: skipped,
          staleFrameDrops: staleDrops,
          audioAgeMs: audioClock ? Math.round(time - audioClock.atLocal) : null,
        })
      }
      animation = scope.requestAnimationFrame(tick)
    }

    take = (message) => {
      if (message.type === 'frame') {
        const { picture } = message
        const staleRequest = message.request < request
        const staleRevision = message.request === request && message.revision < latestRevision
        if (closed || staleRequest || staleRevision) {
          if (!closed && (staleRequest || staleRevision)) {
            staleFrameDrops += 1
            if (staleFrameDrops === 1) {
              emitDiag('stale_frame_drop', {
                frameReq: message.request,
                currentReq: request,
                frameRev: message.revision,
                currentRev: latestRevision,
                n: message.n,
              })
            }
          }
          picture.close()
          return
        }
        if (message.request > request) {
          const prevReq = request
          const droppedQueued = queue.length
          request = message.request
          latestRevision = message.revision
          audioClock = null
          fallbehindStreak = 0
          lastPresentedFromCache = Boolean(message.fromCache)
          empty(false)
          start = null
          if (playing) playingSince = scope.performance.now()
          emitDiag('request_change', {
            prevReq,
            nextReq: message.request,
            droppedQueued,
            n: message.n,
            playing,
          })
        } else if (message.revision > latestRevision) {
          latestRevision = message.revision
        }
        if (!playing) {
          if (!draw(picture)) return post({ type: 'skipped', n: message.n })
          const now = scope.performance.now()
          lastPresentedN = message.n
          lastPresentedAt = now
          lastPresentedFromCache = Boolean(message.fromCache)
          const nowAbs = abs(now)
          post({ type: 'presented', n: message.n, revision: message.revision, request, atAbs: nowAbs, atRawAbs: nowAbs, dueAbs: message.arrivedAbs, arrivedAbs: message.arrivedAbs })
          return
        }
        queue.push({ n: message.n, tick: message.tick, revision: message.revision, picture, arrivedAbs: message.arrivedAbs, fromCache: Boolean(message.fromCache) })
      } else if (message.type === 'playing') {
        const prevPlaying = playing
        const hadStart = start !== null
        const prevQueueLen = queue.length
        playing = message.value
        if (playing) {
          if (!prevPlaying) {
            playingSince = scope.performance.now()
            audioClock = null
            fallbehindStreak = 0
          }
        } else {
          playingSince = null
          start = null
          audioClock = null
          fallbehindStreak = 0
          empty(false)
        }
        if (prevPlaying !== playing) {
          emitDiag('playing_set', {
            value: playing,
            queueLen: prevQueueLen,
            request,
            hadStart,
          })
        }
      } else if (message.type === 'rate') {
        playbackRate = Number.isFinite(message.rate) && message.rate > 0 ? message.rate : 1
        fallbehindStreak = 0
      } else if (message.type === 'frames') {
        totalFrames = Math.max(0, Math.round(message.frames))
      } else if (message.type === 'audioClock') {
        if (playing && message.playing) {
          audioClock = {
            timeSeconds: message.timeSeconds,
            atLocal: message.atAbs - scope.performance.timeOrigin,
          }
        } else {
          audioClock = null
        }
      } else if (message.type === 'size') {
        const nextWidth = Math.max(1, message.width)
        const nextHeight = Math.max(1, message.height)
        if (canvas.width === nextWidth && canvas.height === nextHeight) return
        canvas.width = nextWidth
        canvas.height = nextHeight
        blitShown()
      } else if (message.type === 'capture') {
        void capture(message.id, message.extended === true)
      } else if (message.type === 'rearmFallbehind') {
        if (message.request === fallbehindSentForRequest) {
          fallbehindSentForRequest = -1
          fallbehindStreak = 0
        }
      } else if (message.type === 'close') {
        closed = true
        scope.cancelAnimationFrame(animation)
        for (const queued of queue.splice(0)) queued.picture.close()
        const finish = () => {
          for (const picture of drawing) picture.close()
          drawing.clear()
          shown?.destroy()
          shown = null
          try {
            context.unconfigure()
          } catch {}
          device.destroy()
          post({ type: 'closed' })
        }
        if (drawing.size === 0) return finish()
        let finished = false
        const once = () => {
          if (finished) return
          finished = true
          finish()
        }
        device.queue.onSubmittedWorkDone().then(once, once)
        setTimeout(once, CLOSE_WAIT_MS)
      }
    }
    if (closed) {
      try {
        context.unconfigure()
      } catch {}
      device.destroy()
      return
    }
    for (const message of early.splice(0)) take(message)
    if (closed) return
    animation = scope.requestAnimationFrame(tick)
    post({ type: 'ready' })
  }
}
