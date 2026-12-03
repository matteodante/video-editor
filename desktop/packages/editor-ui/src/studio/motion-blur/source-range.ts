import type { MotionBlurSample } from './weights'

export function restrictToSourceRange(
  samples: readonly MotionBlurSample[],
  frameCount: number,
): readonly MotionBlurSample[] {
  if (!Number.isSafeInteger(frameCount) || frameCount < 1) {
    throw new RangeError(`restrictToSourceRange: frameCount must be a whole number >= 1, got ${frameCount}`)
  }
  if (samples.length === 0) throw new RangeError('restrictToSourceRange: a plan has no sample')
  const inside = samples.filter((s) => s.sourceFrame >= 0 && s.sourceFrame < frameCount)
  if (inside.length === samples.length) return samples
  if (inside.length === 0) {
    const nearest = samples[0]!.sourceFrame < 0 ? 0 : frameCount - 1
    const extent = samples.reduce((total, s) => total + s.extent, 0)
    return [{ sourceFrame: nearest, weight: 1, extent }]
  }
  const sum = inside.reduce((total, s) => total + s.weight, 0)
  return inside.map((s) => ({ sourceFrame: s.sourceFrame, weight: s.weight / sum, extent: s.extent }))
}
