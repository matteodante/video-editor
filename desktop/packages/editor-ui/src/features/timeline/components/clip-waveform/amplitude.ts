const PEAK_WEIGHT = 0.85
const MEAN_WEIGHT = 0.15
const PERCEPTUAL_GAMMA = 0.72

export function computeWaveformAmplitude(
  windowPeak: number,
  windowSum: number,
  sampleCount: number,
  normalizationPeak: number,
): number {
  if (sampleCount <= 0 || normalizationPeak <= 0) {
    return 0
  }
  const peak = Math.min(1, windowPeak / normalizationPeak)
  const mean = Math.min(1, windowSum / sampleCount / normalizationPeak)
  const linear = peak * PEAK_WEIGHT + mean * MEAN_WEIGHT
  return linear <= 0.001 ? 0 : Math.pow(linear, PERCEPTUAL_GAMMA)
}
