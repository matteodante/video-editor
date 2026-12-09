/**
 * RIFE v4.x frame interpolation on onnxruntime-web.
 *
 * Model: https://huggingface.co/walterlow/RIFE_fp32_timestep (MIT). This is `FuryTMP/RIFE_fp32`
 * with one change: that export was traced with `timestep = 0.5`, folding the value into a
 * `Constant` and leaving a graph that could only ever emit the midpoint of its two inputs. The
 * constant is promoted to a scalar `timestep` input, which restores arbitrary-phase
 * interpolation. Output at `t = 0.5` is bit-identical to the original, and the folded graph has
 * the same node count, so the extra input costs nothing.
 *
 * Two non-obvious things, both measured against this exact file:
 *
 * 1. `freeDimensionOverrides` is load-bearing, not an optimization. Left dynamic, the graph's
 *    per-warp meshgrid construction leaves 18 `ConstantOfShape` nodes on the CPU EP, and each
 *    of the 14 `GridSample` warps then round-trips a full-resolution grid across the
 *    GPU/CPU boundary. Pinning the input dims lets ORT constant-fold the graph from 1362 to
 *    301 nodes with *zero* ops outside the WebGPU EP.
 *
 * 2. Sessions are per-resolution, because of (1). Creating one costs ~500ms, so they are
 *    cached and reused across a whole bake.
 *
 * The endpoints are not exact: `t = 0` does not reproduce `left`, nor `t = 1` `right`. That is a
 * property of the upstream weights and is harmless here, because the source frames are passed
 * through verbatim and never synthesized. Only `0 < t < 1` is meaningful.
 */
import { createLogger } from '@/shared/logging/logger'
import { fetchOnnxModelBytes } from '@/shared/utils/onnx-model-cache'
import { getOrt, type OrtModule, type OrtSession } from '@/shared/utils/ort-runtime'
import { planarRgbLength } from '@/shared/utils/planar-rgb'
import { concatPlanarPair } from './frame-tensor'

const logger = createLogger('RifeInterpolator')

const RIFE_MODEL_URL =
  'https://huggingface.co/walterlow/RIFE_fp32_timestep/resolve/main/RIFE_fp32_timestep.onnx'

export const RIFE_MAX_RENDER_PIXELS = 1920 * 1088

export type RifeBackend = 'webgpu' | 'wasm'

export interface RifeLoadProgress {
  receivedBytes: number
  totalBytes: number
  fromCache: boolean
}

export interface RifeInterpolatorOptions {
  onDownloadProgress?: (progress: RifeLoadProgress) => void
}

interface SessionEntry {
  session: OrtSession
  width: number
  height: number
}

export class RifeInterpolator {
  private modelBytes: Uint8Array | null = null
  private ort: OrtModule | null = null
  private backend: RifeBackend = 'wasm'
  private readonly sessions = new Map<string, SessionEntry>()
  private readyPromise: Promise<void> | null = null

  constructor(private readonly options: RifeInterpolatorOptions = {}) {}

  get activeBackend(): RifeBackend {
    return this.backend
  }

  ready(): Promise<void> {
    if (!this.readyPromise) {
      this.readyPromise = this.load().catch((error) => {
        this.readyPromise = null
        throw error
      })
    }
    return this.readyPromise
  }

  private async load(): Promise<void> {
    const ort = await getOrt()
    this.ort = ort

    const bytes = await fetchOnnxModelBytes(
      RIFE_MODEL_URL,
      (receivedBytes, totalBytes, fromCache) =>
        this.options.onDownloadProgress?.({ receivedBytes, totalBytes, fromCache }),
    )
    this.modelBytes = new Uint8Array(bytes)

    const hasWebGpu =
      typeof navigator !== 'undefined' && 'gpu' in navigator && Boolean(navigator.gpu)
    this.backend = hasWebGpu ? 'webgpu' : 'wasm'
    logger.info('RIFE model loaded', {
      bytes: this.modelBytes.byteLength,
      backend: this.backend,
    })
  }

  private sessionKey(width: number, height: number): string {
    return `${width}x${height}`
  }

  private async getSession(width: number, height: number): Promise<OrtSession> {
    const key = this.sessionKey(width, height)
    const existing = this.sessions.get(key)
    if (existing) return existing.session

    const ort = this.ort
    const bytes = this.modelBytes
    if (!ort || !bytes) {
      throw new Error('RifeInterpolator.ready() must resolve before interpolate()')
    }

    const create = (backend: RifeBackend): Promise<OrtSession> =>
      ort.InferenceSession.create(bytes, {
        executionProviders: [backend],
        graphOptimizationLevel: 'all',
        freeDimensionOverrides: {
          dynamic_dim_0: 1,
          dynamic_dim_1: 6,
          dynamic_dim_2: height,
          dynamic_dim_3: width,
        },
      })

    let session: OrtSession
    try {
      session = await create(this.backend)
    } catch (error) {
      if (this.backend === 'wasm') throw error
      logger.warn('RIFE WebGPU session failed, falling back to wasm', { key, error })
      this.backend = 'wasm'
      session = await create('wasm')
    }

    this.sessions.set(key, { session, width, height })
    return session
  }

  async interpolate(
    left: Float32Array,
    right: Float32Array,
    width: number,
    height: number,
    timestep: number,
  ): Promise<Float32Array> {
    const ort = this.ort
    if (!ort) throw new Error('RifeInterpolator.ready() must resolve before interpolate()')
    if (!(timestep > 0 && timestep < 1)) {
      throw new Error(`RIFE timestep must be in (0, 1), got ${timestep}`)
    }

    const session = await this.getSession(width, height)
    const input = concatPlanarPair(left, right, width, height)

    const tensor = new ort.Tensor('float32', input, [1, 6, height, width])
    const phase = new ort.Tensor('float32', new Float32Array([timestep]), [])
    try {
      const results = await session.run({ input: tensor, timestep: phase })
      const output = results.output
      if (!output) throw new Error('RIFE session returned no `output` tensor')

      const data = output.data as Float32Array
      const expected = planarRgbLength(width, height)
      if (data.length !== expected) {
        throw new Error(`RIFE output length ${data.length}, expected ${expected}`)
      }
      const frame = new Float32Array(data)
      output.dispose?.()
      return frame
    } finally {
      tensor.dispose?.()
      phase.dispose?.()
    }
  }
}

const evenFloor = (value: number): number => Math.max(2, Math.floor(value / 2) * 2)

export function clampRenderSize(
  width: number,
  height: number,
  maxPixels: number = RIFE_MAX_RENDER_PIXELS,
): { width: number; height: number } {
  if (!(width > 0) || !(height > 0)) {
    throw new Error(`clampRenderSize: invalid source size ${width}x${height}`)
  }
  const pixels = width * height
  if (pixels <= maxPixels) {
    return { width: evenFloor(width), height: evenFloor(height) }
  }
  const scale = Math.sqrt(maxPixels / pixels)
  return { width: evenFloor(width * scale), height: evenFloor(height * scale) }
}
