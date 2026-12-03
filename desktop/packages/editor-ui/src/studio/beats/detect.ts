const LOW_PASS_HZ = 150

const HOP_SECONDS = 0.005

const MIN_GAP_SECONDS = 0.2

const REFERENCE_HOPS = 6

const ADAPTIVE_WINDOW_SECONDS = 1

const DEFAULT_BEAT_STRENGTH = 0.5

export interface BeatDetectionOptions {
  strength?: number
}

export function normalizeBeatStrength(strength: number | undefined): number {
  if (strength === undefined || !Number.isFinite(strength)) return DEFAULT_BEAT_STRENGTH
  return Math.min(1, Math.max(0, strength))
}

const MIN_LOW_BAND_SHARE = 0.4

const SHARE_HOPS = 3

interface Envelopes {
  low: Float32Array
  full: Float32Array
  hopSeconds: number
}

function envelopes(samples: Float32Array, sampleRate: number): Envelopes {
  const hop = Math.max(1, Math.round(sampleRate * HOP_SECONDS))
  const hops = Math.floor(samples.length / hop)
  const low = new Float32Array(hops)
  const full = new Float32Array(hops)
  const alpha = 1 - Math.exp((-2 * Math.PI * LOW_PASS_HZ) / sampleRate)
  let first = 0
  let second = 0
  let index = 0
  for (let h = 0; h < hops; h += 1) {
    let lowSum = 0
    let fullSum = 0
    for (let i = 0; i < hop; i += 1, index += 1) {
      const sample = samples[index] as number
      first += alpha * (sample - first)
      second += alpha * (first - second)
      lowSum += second * second
      fullSum += sample * sample
    }
    low[h] = Math.sqrt(lowSum / hop)
    full[h] = Math.sqrt(fullSum / hop)
  }
  return { low, full, hopSeconds: hop / sampleRate }
}

function isLowBandHit({ low, full }: Envelopes, h: number): boolean {
  let lowPeak = 0
  let fullPeak = 0
  for (let k = h; k < Math.min(low.length, h + SHARE_HOPS); k += 1) {
    lowPeak = Math.max(lowPeak, low[k] as number)
    fullPeak = Math.max(fullPeak, full[k] as number)
  }
  return lowPeak >= MIN_LOW_BAND_SHARE * fullPeak
}

function onsetStrength(envelope: Float32Array): Float32Array {
  const onset = new Float32Array(envelope.length)
  let window = 0
  for (let h = 0; h < envelope.length; h += 1) {
    const count = Math.min(h, REFERENCE_HOPS)
    const reference = count > 0 ? window / count : (envelope[h] as number)
    onset[h] = Math.max(0, (envelope[h] as number) - reference)
    window += envelope[h] as number
    if (h >= REFERENCE_HOPS) window -= envelope[h - REFERENCE_HOPS] as number
  }
  return onset
}

function prefixSums(values: Float32Array): Float64Array {
  const sums = new Float64Array(values.length + 1)
  for (let i = 0; i < values.length; i += 1) {
    sums[i + 1] = (sums[i] as number) + (values[i] as number)
  }
  return sums
}

function isLocalMaximum(onset: Float32Array, h: number, neighbourhood: number): boolean {
  const value = onset[h] as number
  const lo = Math.max(0, h - neighbourhood)
  const hi = Math.min(onset.length - 1, h + neighbourhood)
  for (let k = lo; k <= hi; k += 1) {
    const other = onset[k] as number
    if (other > value || (other === value && k < h)) return false
  }
  return true
}

function pickCandidates(bands: Envelopes, onset: Float32Array, strength: number): number[] {
  let peak = 0
  for (let h = 0; h < onset.length; h += 1) peak = Math.max(peak, onset[h] as number)
  if (peak < 1e-4) return []

  const sums = prefixSums(onset)
  const around = Math.max(1, Math.round(ADAPTIVE_WINDOW_SECONDS / bands.hopSeconds))
  const neighbourhood = Math.max(1, Math.round(MIN_GAP_SECONDS / 2 / bands.hopSeconds))
  const adaptiveFactor = 1.5 + 3 * strength
  const shareOfPeak = 0.05 + 0.55 * strength

  const candidates: number[] = []
  for (let h = 0; h < onset.length; h += 1) {
    const value = onset[h] as number
    if (value < shareOfPeak * peak) continue
    const from = Math.max(0, h - around)
    const to = Math.min(onset.length, h + around + 1)
    const mean = ((sums[to] as number) - (sums[from] as number)) / (to - from)
    if (value < adaptiveFactor * mean) continue
    if (isLocalMaximum(onset, h, neighbourhood) && isLowBandHit(bands, h)) candidates.push(h)
  }
  return candidates
}

function applyMinimumGap(candidates: number[], onset: Float32Array, gapHops: number): number[] {
  const byStrength = candidates.toSorted(
    (a, b) => (onset[b] as number) - (onset[a] as number) || a - b,
  )
  const kept: number[] = []
  for (const h of byStrength) {
    if (kept.every((other) => Math.abs(other - h) >= gapHops)) kept.push(h)
  }
  return kept.toSorted((a, b) => a - b)
}

export function detectBeats(
  samples: Float32Array,
  sampleRate: number,
  options: BeatDetectionOptions = {},
): number[] {
  if (!(sampleRate > 0) || samples.length === 0) return []
  const bands = envelopes(samples, sampleRate)
  const onset = onsetStrength(bands.low)
  const candidates = pickCandidates(bands, onset, normalizeBeatStrength(options.strength))
  const gapHops = Math.max(1, Math.round(MIN_GAP_SECONDS / bands.hopSeconds))
  return applyMinimumGap(candidates, onset, gapHops).map((h) => h * bands.hopSeconds)
}
