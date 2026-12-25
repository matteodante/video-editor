const PRECISE_RENDER_FORMAT = 'rgba16float' as const

export interface EffectParam {
  /** `layer` holds the id of another item in the same composition, `''` for none. */
  type: 'number' | 'boolean' | 'select' | 'color' | 'point' | 'json' | 'text' | 'layer'
  label: string
  default: number | boolean | string
  min?: number
  max?: number
  step?: number
  /** Whole-number counts (e.g. samples, levels, segments) stay rounded to `step` when typed. */
  integer?: boolean
  options?: { value: string; label: string }[]
  animatable?: boolean
  quality?: boolean
  visibleWhen?: (params: Record<string, number | boolean | string>) => boolean
}

export interface EffectDataTexturePayload {
  width: number
  height: number
  depth: number
  data: Uint8Array | Float32Array
}

export interface EffectDataTextureSpec {
  dimension: '2d' | '3d'
  key: (params: Record<string, number | boolean | string>) => string
  build: (params: Record<string, number | boolean | string>) => EffectDataTexturePayload
}

export const EFFECT_TEXTURE_FORMAT = PRECISE_RENDER_FORMAT

const EFFECT_BYTE_TEXTURE_FORMAT = 'rgba8unorm' as const satisfies GPUTextureFormat

export type EffectChainFormat = typeof EFFECT_TEXTURE_FORMAT | typeof EFFECT_BYTE_TEXTURE_FORMAT

export const EFFECT_CHAIN_STORAGE_FORMAT = 'EFFECT_CHAIN_STORAGE_FORMAT'

interface GpuEffectComputeSpec {
  dispatch: (width: number, height: number) => [number, number, number]
}

export interface GpuEffectDefinition {
  id: string
  name: string
  category: GpuEffectCategory
  shader: string
  entryPoint: string
  uniformSize: number
  params: Record<string, EffectParam>
  packUniforms: (
    params: Record<string, number | boolean | string>,
    width: number,
    height: number,
    timelineTimeSeconds?: number,
  ) => Float32Array | null
  dataTexture?: EffectDataTextureSpec
  compute?: GpuEffectComputeSpec
}

export type GpuEffectCategory = 'color' | 'blur' | 'distort' | 'stylize' | 'keying'

export interface GpuEffectInstance {
  timelineTimeSeconds?: number
  id: string
  type: string
  name: string
  enabled: boolean
  params: Record<string, number | boolean | string>
}
