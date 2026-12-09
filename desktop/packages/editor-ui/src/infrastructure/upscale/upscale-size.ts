import { UPSCALE_FACTOR } from './upscale-variant'

export const UPSCALE_MAX_OUTPUT_DIMENSION = 4096
export const UPSCALE_MAX_OUTPUT_PIXELS = 3840 * 2160

export interface UpscaleSize {
  width: number
  height: number
}

export function upscaledSize(width: number, height: number): UpscaleSize {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
    throw new Error(`upscaledSize: invalid source size ${width}x${height}`)
  }
  return { width: width * UPSCALE_FACTOR, height: height * UPSCALE_FACTOR }
}

export function canUpscale(width: number, height: number): boolean {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
    return false
  }
  const out = upscaledSize(width, height)
  return (
    out.width <= UPSCALE_MAX_OUTPUT_DIMENSION &&
    out.height <= UPSCALE_MAX_OUTPUT_DIMENSION &&
    out.width * out.height <= UPSCALE_MAX_OUTPUT_PIXELS
  )
}
