import { DotLottie } from '@lottiefiles/dotlottie-web'
import { isLiveObjectUrl } from '@/_legacy/infrastructure/browser/object-url-registry'
import type { LottieSlotValue } from './lottie-slots'
// Bundle the WASM alongside the app so it resolves without the default CDN.
// Use the package's `exports`-mapped subpath (NOT `/dist/...`) so Node's strict
// exports resolution (Vitest) can resolve it too, not just Vite.
import wasmUrl from '@lottiefiles/dotlottie-web/dotlottie-player.wasm?url'
import { createLogger } from '@/shared/logging/logger'

const log = createLogger('lottie-provider')

let wasmConfigured = false

function ensureLottieWasm(): void {
  if (wasmConfigured) return
  DotLottie.setWasmUrl(wasmUrl)
  wasmConfigured = true
}

export function isRenderableLottieSrc(src: string | undefined | null): src is string {
  if (!src) return false
  if (src.startsWith('blob:')) return isLiveObjectUrl(src)
  return true
}

export interface LottieFrameMapInput {
  localFrame: number
  projectFps: number
  speed: number
  totalFrames: number
  frameRate: number
  loop: boolean
  reversed?: boolean
  loopMode?: 'loop' | 'pingpong'
  segmentStart?: number
  segmentEnd?: number
}

export function mapTimelineFrameToLottieFrame({
  localFrame,
  projectFps,
  speed,
  totalFrames,
  frameRate,
  loop,
  reversed = false,
  loopMode = 'loop',
  segmentStart,
  segmentEnd,
}: LottieFrameMapInput): number {
  if (totalFrames <= 0 || projectFps <= 0 || frameRate <= 0) return 0
  const maxFrame = totalFrames - 1

  const segStart = Math.max(0, Math.min(segmentStart ?? 0, maxFrame))
  const segEnd = Math.max(segStart, Math.min(segmentEnd ?? maxFrame, maxFrame))
  const segSpan = segEnd - segStart
  if (segSpan <= 0) return segStart

  const elapsed = (localFrame / projectFps) * (speed ?? 1) * frameRate

  let offset: number
  if (loop) {
    if (loopMode === 'pingpong') {
      const period = segSpan * 2
      const m = ((elapsed % period) + period) % period
      offset = m <= segSpan ? m : period - m
    } else {
      const frameCount = segSpan + 1
      offset = ((elapsed % frameCount) + frameCount) % frameCount
    }
  } else {
    offset = Math.max(0, Math.min(elapsed, segSpan))
  }

  const frame = reversed ? segEnd - offset : segStart + offset
  return Math.max(segStart, Math.min(frame, segEnd))
}

export class LottieRenderer {
  private readonly dotLottie: DotLottie
  private readonly _canvas: HTMLCanvasElement | OffscreenCanvas
  private _ready: Promise<void>
  private _loaded = false
  private _destroyed = false

  constructor(config: {
    canvas: HTMLCanvasElement | OffscreenCanvas
    src?: string
    data?: string
    themeData?: string
    slots?: Record<string, LottieSlotValue>
    autoResize?: boolean
  }) {
    ensureLottieWasm()
    this._canvas = config.canvas
    const autoResize = config.autoResize ?? false
    this.dotLottie = new DotLottie({
      canvas: config.canvas,
      src: config.src,
      data: config.data,
      autoplay: false,
      loop: false,
      backgroundColor: '#00000000',
      renderConfig: {
        devicePixelRatio: autoResize ? undefined : 1,
        autoResize,
        freezeOnOffscreen: false,
      },
    })

    this._ready = new Promise<void>((resolve) => {
      const onLoad = () => {
        this._loaded = true
        if (config.themeData) {
          try {
            this.dotLottie.setThemeData(config.themeData)
          } catch {
            // ignore a malformed/unsupported theme — render stays as-authored
          }
        }
        this.applySlots(config.slots)
        resolve()
      }
      if (this.dotLottie.isLoaded) {
        onLoad()
        return
      }
      this.dotLottie.addEventListener('load', onLoad)
      this.dotLottie.addEventListener('loadError', () => {
        log.warn('lottie load failed', { src: config.src })
        resolve()
      })
    })
  }

  get ready(): Promise<void> {
    return this._ready
  }

  get isLoaded(): boolean {
    return this._loaded
  }

  get canvas(): HTMLCanvasElement | OffscreenCanvas {
    return this._canvas
  }

  get totalFrames(): number {
    return this.dotLottie.totalFrames || 1
  }

  get duration(): number {
    return this.dotLottie.duration || this.totalFrames / 30
  }

  get frameRate(): number {
    const d = this.duration
    return d > 0 ? this.totalFrames / d : 30
  }

  private applySlots(slots: Record<string, LottieSlotValue> | undefined): void {
    if (!slots) return
    for (const [id, value] of Object.entries(slots)) {
      try {
        const type = this.dotLottie.getSlotType(id)
        if (type === 'scalar' && typeof value === 'number') {
          this.dotLottie.setScalarSlot(id, value)
        } else if (type === 'vector' && Array.isArray(value)) {
          this.dotLottie.setVectorSlot(id, value)
        }
      } catch {
        // ignore a single bad slot — the rest still apply
      }
    }
  }

  renderFrame(lottieFrame: number): void {
    if (this._destroyed || !this._loaded) return
    this.dotLottie.setFrame(lottieFrame)
  }

  destroy(): void {
    if (this._destroyed) return
    this._destroyed = true
    try {
      this.dotLottie.destroy()
    } catch {
      // ignore teardown races
    }
  }
}

export async function renderLottieThumbnail(
  src: string,
  width: number,
  height: number,
): Promise<Blob | null> {
  const canvas = new OffscreenCanvas(Math.max(1, width), Math.max(1, height))
  const renderer = new LottieRenderer({ canvas, src })
  try {
    await renderer.ready
    if (!renderer.isLoaded) return null
    renderer.renderFrame(Math.floor(renderer.totalFrames * 0.4))
    return await canvas.convertToBlob({ type: 'image/png' })
  } catch {
    return null
  } finally {
    renderer.destroy()
  }
}

export class LottieExportProvider {
  private readonly renderers = new Map<string, LottieRenderer>()
  private readonly signatures = new Map<string, string>()
  private readonly rebuilds = new Map<string, { signature: string; promise: Promise<void> }>()

  async preload(
    key: string,
    src: string,
    width: number,
    height: number,
    data?: string,
    signature?: string,
    themeData?: string,
    slots?: Record<string, LottieSlotValue>,
  ): Promise<void> {
    if (this.renderers.has(key)) return
    const canvas = new OffscreenCanvas(Math.max(1, width), Math.max(1, height))
    const renderer = new LottieRenderer(
      data ? { canvas, data, themeData, slots } : { canvas, src, themeData, slots },
    )
    this.renderers.set(key, renderer)
    if (signature !== undefined) this.signatures.set(key, signature)
    await renderer.ready
  }

  getSignature(key: string): string | undefined {
    return this.signatures.get(key)
  }

  async rebuild(
    key: string,
    src: string,
    width: number,
    height: number,
    data: string | undefined,
    signature: string,
    themeData?: string,
    slots?: Record<string, LottieSlotValue>,
  ): Promise<void> {
    if (this.signatures.get(key) === signature) return
    const inFlight = this.rebuilds.get(key)
    if (inFlight && inFlight.signature === signature) return inFlight.promise

    const promise = (async () => {
      const canvas = new OffscreenCanvas(Math.max(1, width), Math.max(1, height))
      const renderer = new LottieRenderer(
        data ? { canvas, data, themeData, slots } : { canvas, src, themeData, slots },
      )
      await renderer.ready
      const previous = this.renderers.get(key)
      this.renderers.set(key, renderer)
      this.signatures.set(key, signature)
      previous?.destroy()
    })()
    this.rebuilds.set(key, { signature, promise })
    try {
      await promise
    } finally {
      if (this.rebuilds.get(key)?.promise === promise) this.rebuilds.delete(key)
    }
  }

  renderFrame(key: string, lottieFrame: number): OffscreenCanvas | null {
    const renderer = this.renderers.get(key)
    if (!renderer || !renderer.isLoaded) return null
    renderer.renderFrame(lottieFrame)
    return renderer.canvas as OffscreenCanvas
  }

  get(key: string): LottieRenderer | undefined {
    return this.renderers.get(key)
  }

  destroy(): void {
    for (const r of this.renderers.values()) r.destroy()
    this.renderers.clear()
    this.signatures.clear()
    this.rebuilds.clear()
  }
}
