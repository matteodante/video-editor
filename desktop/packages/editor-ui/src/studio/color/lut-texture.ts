import { CUBE_MAX_SIZE, CUBE_MIN_SIZE, type CubeLut3D } from './cube'

export const LUT_TEXTURE_FORMAT = 'rgba16float' as const

export const LUT_TEXTURE_BYTES_PER_TEXEL = 8

const LUT_TEXTURE_USAGE = 0x04 | 0x02

const HALF_ONE_BITS = 0x3c00

export interface LutTextureLayout {
  readonly size: number
  readonly format: typeof LUT_TEXTURE_FORMAT
  readonly bytesPerRow: number
  readonly rowsPerImage: number
  readonly byteLength: number
  readonly descriptor: GPUTextureDescriptor
}

export type LookId = string

export interface LookPass {
  encode(
    encoder: GPUCommandEncoder,
    input: GPUTextureView,
    output: GPUTextureView,
    look: LookId,
    intensity: number,
    size: { readonly width: number; readonly height: number },
  ): void
}

export function createLutTextureLayout(size: number): LutTextureLayout {
  if (!Number.isInteger(size) || size < CUBE_MIN_SIZE || size > CUBE_MAX_SIZE) {
    throw new RangeError(
      `createLutTextureLayout: size must be an integer between ${CUBE_MIN_SIZE} and ${CUBE_MAX_SIZE}, got ${size}`,
    )
  }
  const bytesPerRow = size * LUT_TEXTURE_BYTES_PER_TEXEL
  return {
    size,
    format: LUT_TEXTURE_FORMAT,
    bytesPerRow,
    rowsPerImage: size,
    byteLength: bytesPerRow * size * size,
    descriptor: {
      label: `look lut ${size}`,
      size: { width: size, height: size, depthOrArrayLayers: size },
      format: LUT_TEXTURE_FORMAT,
      dimension: '3d',
      usage: LUT_TEXTURE_USAGE,
      mipLevelCount: 1,
      sampleCount: 1,
    },
  }
}

export function encodeLutTexture(lut: CubeLut3D): Uint8Array {
  const size = lut.size
  if (!Number.isInteger(size) || size < CUBE_MIN_SIZE || size > CUBE_MAX_SIZE) {
    throw new RangeError(
      `encodeLutTexture: size must be an integer between ${CUBE_MIN_SIZE} and ${CUBE_MAX_SIZE}, got ${size}`,
    )
  }
  const entries = size * size * size
  if (lut.data.length !== entries * 3) {
    throw new RangeError(
      `encodeLutTexture: data must hold ${entries * 3} values for ${size}³, got ${lut.data.length}`,
    )
  }
  const bytes = new Uint8Array(entries * LUT_TEXTURE_BYTES_PER_TEXEL)
  let offset = 0
  for (let entry = 0; entry < entries; entry++) {
    const source = entry * 3
    for (let channel = 0; channel < 3; channel++) {
      const bits = floatToHalfBits(lut.data[source + channel] as number)
      bytes[offset++] = bits & 0xff
      bytes[offset++] = bits >>> 8
    }
    bytes[offset++] = HALF_ONE_BITS & 0xff
    bytes[offset++] = HALF_ONE_BITS >>> 8
  }
  return bytes
}

const CONVERT_BUFFER = new ArrayBuffer(4)
const CONVERT_FLOAT = new Float32Array(CONVERT_BUFFER)
const CONVERT_BITS = new Uint32Array(CONVERT_BUFFER)

export function floatToHalfBits(value: number): number {
  CONVERT_FLOAT[0] = value
  const bits = CONVERT_BITS[0] as number
  const sign = (bits >>> 16) & 0x8000
  const exponent = (bits >>> 23) & 0xff
  const mantissa = bits & 0x7fffff
  if (exponent === 0xff) {
    return mantissa === 0 ? sign | 0x7c00 : sign | 0x7e00
  }
  const shifted = exponent - 127 + 15
  if (shifted >= 0x1f) return sign | 0x7c00
  if (shifted <= 0) {
    if (shifted < -10) return sign
    const aligned = (mantissa | 0x800000) >>> (1 - shifted)
    const roundBit = aligned & 0x1000
    const sticky = aligned & 0x0fff
    let half = aligned >>> 13
    if (roundBit !== 0 && (sticky !== 0 || (half & 1) !== 0)) half++
    return sign | half
  }
  const roundBit = mantissa & 0x1000
  const sticky = mantissa & 0x0fff
  let half = (shifted << 10) | (mantissa >>> 13)
  if (roundBit !== 0 && (sticky !== 0 || (half & 1) !== 0)) half++
  return sign | half
}

export function halfBitsToFloat(bits: number): number {
  const value = bits & 0xffff
  const sign = (value & 0x8000) === 0 ? 1 : -1
  const exponent = (value >>> 10) & 0x1f
  const mantissa = value & 0x3ff
  if (exponent === 0) return sign * mantissa * 2 ** -24
  if (exponent === 0x1f) return mantissa === 0 ? sign * Infinity : NaN
  return sign * (1 + mantissa / 1024) * 2 ** (exponent - 15)
}
