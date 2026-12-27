import { offlineOnly } from '@/shared/utils/host-policy'
import { DotLottie } from '@lottiefiles/dotlottie-web'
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
  if (offlineOnly()) {
    // setWasmUrl changes only the primary URL. The library retries its built-in CDN after
    // asynchronous failures, even during later loads. Keep this guard for the renderer lifetime.
    const localFetch = globalThis.fetch.bind(globalThis)
    globalThis.fetch = async (input, init) => {
      const url = new URL(input instanceof Request ? input.url : String(input), location.href)
      if (url.protocol !== 'blob:' && url.protocol !== 'data:' &&
          (url.protocol !== location.protocol || url.host !== location.host)) {
        throw new Error('Offline mode blocks remote assets')
      }
      return localFetch(input, init)
    }
  }
  DotLottie.setWasmUrl(wasmUrl)
  wasmConfigured = true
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

