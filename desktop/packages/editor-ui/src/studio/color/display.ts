import { applyMatrix, D_GAMUT_TO_REC709, DLOG_M_TO_REC709, type Matrix3 } from './gamut'
import { decodeDLog, decodeDLogM } from './log'
import { DLOG_SHOULDER, type Shoulder } from './profiles'
import type { ColorProfileId, Rgb } from './types'

export function srgbEncode(linear: number): number {
  const value = Math.min(Math.max(linear, 0), 1)
  if (value <= 0) {
    return 0
  }
  if (value >= 1) {
    return 1
  }
  return value < 0.0031308 ? 12.92 * value : 1.055 * value ** (1 / 2.4) - 0.055
}

export function srgbDecode(encoded: number): number {
  const value = Math.min(Math.max(encoded, 0), 1)
  if (value <= 0) {
    return 0
  }
  if (value >= 1) {
    return 1
  }
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
}

export function applyShoulder(linear: number, shoulder: Shoulder): number {
  const exposed = Math.max(linear, 0) * shoulder.exposure
  return (exposed * (1 + exposed / shoulder.white ** 2)) / (1 + exposed)
}

interface ProfilePipeline {
  readonly decode: (code: number) => number
  readonly matrix: Matrix3
  readonly shoulder: Shoulder | null
}

const PROFILE_PIPELINES: Record<Exclude<ColorProfileId, 'none'>, ProfilePipeline> = {
  dlog: { decode: decodeDLog, matrix: D_GAMUT_TO_REC709, shoulder: DLOG_SHOULDER },
  'dlog-m': { decode: decodeDLogM, matrix: DLOG_M_TO_REC709, shoulder: null },
}

export function transform(code: Rgb, profile: ColorProfileId): Rgb {
  if (profile === 'none') {
    return code
  }
  const pipeline = PROFILE_PIPELINES[profile]
  const linear = [
    pipeline.decode(code[0]),
    pipeline.decode(code[1]),
    pipeline.decode(code[2]),
  ] as const
  const mapped = applyMatrix(pipeline.matrix, linear)
  const shoulder = pipeline.shoulder
  const toned = shoulder
    ? ([
        applyShoulder(mapped[0], shoulder),
        applyShoulder(mapped[1], shoulder),
        applyShoulder(mapped[2], shoulder),
      ] as const)
    : mapped
  return [srgbEncode(toned[0]), srgbEncode(toned[1]), srgbEncode(toned[2])]
}
