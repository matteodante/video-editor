import { EffectsPipeline, getGpuEffect } from '@/infrastructure/gpu-effects'
import type { GpuEffectDefinition } from '@/infrastructure/gpu-effects'
import { createLogger } from '@/shared/logging/logger'
import { encodeLutData } from '@/infrastructure/gpu-effects/lut/cube-lut'
import sampleUrl from './sample.svg'

const log = createLogger('EffectPreview')

export const PREVIEW_WIDTH = 160
export const PREVIEW_HEIGHT = 90

type EffectParams = Record<string, number | boolean | string>

let pipeline: EffectsPipeline | null = null
let pipelinePromise: Promise<EffectsPipeline | null> | null = null

export function ensureEffectPreviewPipeline(): Promise<EffectsPipeline | null> {
  if (pipelinePromise) return pipelinePromise
  pipelinePromise = (async () => {
    try {
      pipeline = await EffectsPipeline.create()
      return pipeline
    } catch (error) {
      log.warn('Failed to initialize effect preview pipeline', { error: String(error) })
      return null
    }
  })()
  return pipelinePromise
}

export function getReadyEffectPreviewPipeline(): EffectsPipeline | null {
  return pipeline
}

let sampleCache: Promise<OffscreenCanvas | null> | null = null

export function getEffectPreviewSample(): Promise<OffscreenCanvas | null> {
  if (sampleCache) return sampleCache
  sampleCache = (async () => {
    if (typeof OffscreenCanvas === 'undefined') return null
    try {
      const img = new Image()
      img.src = sampleUrl
      await img.decode()
      const oc = new OffscreenCanvas(PREVIEW_WIDTH, PREVIEW_HEIGHT)
      const ctx = oc.getContext('2d')
      if (!ctx) throw new Error('2d context unavailable for sample frame')
      ctx.drawImage(img, 0, 0, PREVIEW_WIDTH, PREVIEW_HEIGHT)
      return oc
    } catch (error) {
      log.warn('Failed to decode effect preview sample', { error: String(error) })
      return null
    }
  })()
  return sampleCache
}

const SHOWCASE_PARAM_OVERRIDES: Readonly<Record<string, EffectParams>> = {
  'gpu-curves': { masterShadowY: 0.1, masterHighlightY: 0.91 },
  'gpu-hue-curves': {
    hueVsHuePoints: JSON.stringify([[0, 0.57], [0.35, 0.64], [0.65, 0.38]]),
    hueVsSatPoints: JSON.stringify([[0, 0.78], [0.45, 0.6], [0.75, 0.82]]),
  },
  // A red-fastest 2³ cube with cool shadows and warm highlights.
  'gpu-lut': {
    lutSize: '2',
    lutData: encodeLutData(new Uint8Array([
      0, 30, 65, 255, 255, 48, 36, 255, 38, 207, 48, 255, 255, 222, 26, 255,
      0, 57, 222, 255, 255, 75, 193, 255, 38, 234, 205, 255, 255, 249, 183, 255,
    ])),
  },
  // Pushing all 26 additive lift/gamma/gain/exposure/offset params to +30% blows out to solid white.
  'gpu-color-wheels': {
    temperature: 22,
    saturation: 28,
    contrast: 1.12,
    shadowsHue: 215,
    shadowsAmount: 0.35,
    highlightsHue: 38,
    highlightsAmount: 0.32,
  },
}

export function getShowcaseParams(def: GpuEffectDefinition): EffectParams {
  const override = SHOWCASE_PARAM_OVERRIDES[def.id]
  const params: EffectParams = {}
  for (const [key, param] of Object.entries(def.params)) {
    if (override) {
      params[key] = override[key] ?? param.default
      continue
    }
    if (param.type === 'number') {
      const min = param.min ?? 0
      const max = param.max ?? 1
      const dflt = param.default as number
      if (dflt === min) {
        params[key] = min + (max - min) * 0.3
      } else if (dflt === max) {
        params[key] = dflt
      } else {
        params[key] = dflt + (max - dflt) * 0.3
      }
    } else {
      params[key] = param.default
    }
  }
  return params
}

export function blendParams(gpuEffectType: string, target: EffectParams, t: number): EffectParams {
  const def = getGpuEffect(gpuEffectType)
  if (!def) return target
  const out: EffectParams = {}
  for (const [key, param] of Object.entries(def.params)) {
    const goal = target[key] ?? param.default
    if (param.type === 'number' && typeof goal === 'number') {
      const fadesFromZero =
        (gpuEffectType === 'gpu-lut' && key === 'intensity') ||
        (gpuEffectType === 'gpu-hue-curves' && key === 'strength')
      const base = fadesFromZero ? 0 : param.default as number
      out[key] = base + (goal - base) * t
    } else {
      out[key] = goal
    }
  }
  return out
}

export function prewarmEffectPreviews(): void {
  void ensureEffectPreviewPipeline()
  void getEffectPreviewSample()
}
