import { framesDiffer } from './frame-tensor'
import type { InterpolationFactor } from './interpolation-factor'
import { isSupportedInterpolationFactor } from './interpolation-factor'

export type PhaseInterpolator = (
  left: Float32Array,
  right: Float32Array,
  timestep: number,
) => Promise<Float32Array>

const STATIC_GAP_THRESHOLD = 3 / 255

export async function interpolateGap(
  left: Float32Array,
  right: Float32Array,
  factor: InterpolationFactor,
  interpolate: PhaseInterpolator,
  staticThreshold: number = STATIC_GAP_THRESHOLD,
): Promise<Float32Array[]> {
  if (!isSupportedInterpolationFactor(factor)) {
    throw new Error(`Unsupported interpolation factor: ${factor}`)
  }

  if (!framesDiffer(left, right, staticThreshold)) {
    return new Array<Float32Array>(factor - 1).fill(left)
  }

  const frames: Float32Array[] = []
  for (let k = 1; k < factor; k++) {
    frames.push(await interpolate(left, right, k / factor))
  }
  return frames
}
