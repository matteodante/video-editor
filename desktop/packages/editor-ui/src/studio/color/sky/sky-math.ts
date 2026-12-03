export interface SkyParams {
  skyColor: readonly [number, number, number]
  horizonColor: readonly [number, number, number]
  horizon: number
  angle: number
  softness: number
  strength: number
  density: number
  lumaThreshold: number
  satLimit: number
  protection: number
}

export const SKY_DEFAULTS: SkyParams = {
  skyColor: [0x4a / 255, 0x7f / 255, 0xb5 / 255],
  horizonColor: [0xc9 / 255, 0xd6 / 255, 0xe2 / 255],
  horizon: 0.5,
  angle: 0,
  softness: 0.3,
  strength: 0.8,
  density: 0.6,
  lumaThreshold: 0.55,
  satLimit: 0.3,
  protection: 0.85,
}

export const LUMA_RAMP = 0.15
export const SAT_RAMP = 0.15

type Rgb = readonly [number, number, number]

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.min(Math.max((x - edge0) / (edge1 - edge0), 0), 1)
  return t * t * (3 - 2 * t)
}

function luma601(c: Rgb): number {
  return 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

export function heightAboveHorizon(
  uv: readonly [number, number],
  params: Pick<SkyParams, 'horizon' | 'angle'>,
  aspect: number,
): number {
  const angle = (params.angle * Math.PI) / 180
  const dx = (uv[0] - 0.5) * aspect
  const dy = uv[1] - params.horizon
  return dx * Math.sin(angle) - dy * Math.cos(angle)
}

function skyRegion(height: number, softness: number): number {
  const edge = Math.max(softness, 0.001) * 0.5
  return smoothstep(-edge, edge, height)
}

export function skyFill(height: number, params: SkyParams): Rgb {
  const span = Math.max(params.horizon, 0.05)
  const s = smoothstep(0, 1, Math.min(Math.max(height / span, 0), 1))
  return [
    params.horizonColor[0] + (params.skyColor[0] - params.horizonColor[0]) * s,
    params.horizonColor[1] + (params.skyColor[1] - params.horizonColor[1]) * s,
    params.horizonColor[2] + (params.skyColor[2] - params.horizonColor[2]) * s,
  ]
}

export function skyLikelihood(c: Rgb, params: SkyParams): number {
  const maxC = Math.max(c[0], c[1], c[2])
  const minC = Math.min(c[0], c[1], c[2])
  const sat = (maxC - minC) / (maxC + 0.001)
  const bright = smoothstep(params.lumaThreshold - LUMA_RAMP, params.lumaThreshold + LUMA_RAMP, luma601(c))
  const plain = 1 - smoothstep(params.satLimit, params.satLimit + SAT_RAMP, sat)
  return bright * plain
}

export function skyMask(
  c: Rgb,
  uv: readonly [number, number],
  params: SkyParams,
  aspect: number,
): number {
  const height = heightAboveHorizon(uv, params, aspect)
  const select = 1 - params.protection + params.protection * skyLikelihood(c, params)
  return Math.min(Math.max(skyRegion(height, params.softness) * params.strength * select, 0), 1)
}

export function skyPixel(
  c: Rgb,
  uv: readonly [number, number],
  params: SkyParams,
  aspect: number,
): [number, number, number] {
  const mask = skyMask(c, uv, params, aspect)
  const fill = skyFill(heightAboveHorizon(uv, params, aspect), params)
  const shift = (luma601(c) - luma601(fill)) * (1 - params.density)
  const out: [number, number, number] = [0, 0, 0]
  for (let i = 0; i < 3; i += 1) {
    const filled = Math.min(Math.max(fill[i]! + shift, 0), 1)
    out[i] = c[i]! + (filled - c[i]!) * mask
  }
  return out
}
