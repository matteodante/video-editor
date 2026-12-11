export interface ShotColorMatchFrame {
  data: Uint8ClampedArray | Uint8Array
  width: number
  height: number
}

export interface ShotColorMatchOutput {
  slopeR: number
  slopeG: number
  slopeB: number
  offsetR: number
  offsetG: number
  offsetB: number
  powerR: number
  powerG: number
  powerB: number
  saturation: number
  sourceLumaMean: number
  referenceLumaMean: number
  sampleCount: number
}

const QUANTILES = [
  0.03, 0.07, 0.12, 0.18, 0.24, 0.3, 0.36, 0.42, 0.48, 0.54, 0.6, 0.66, 0.72, 0.78, 0.84, 0.9, 0.95,
]
const MAX_SAMPLES = 16384
const INV_PHI = 0.6180339887498949

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v))
}

function round4(v: number): number {
  return Math.round(v * 10000) / 10000
}

function luma709(r: number, g: number, b: number): number {
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

function collectSamples(frame: ShotColorMatchFrame): Array<[number, number, number]> {
  const pixelCount = Math.floor(frame.data.length / 4)
  if (pixelCount <= 0) return []
  const stride = Math.max(1, Math.ceil(pixelCount / MAX_SAMPLES))
  const samples: Array<[number, number, number]> = []
  for (let i = 0; i < pixelCount; i += stride) {
    const off = i * 4
    const a = (frame.data[off + 3] ?? 255) / 255
    if (a < 0.5) continue
    samples.push([
      (frame.data[off] ?? 0) / 255,
      (frame.data[off + 1] ?? 0) / 255,
      (frame.data[off + 2] ?? 0) / 255,
    ])
  }
  return samples
}

function sortedQuantiles(values: number[]): number[] {
  values.sort((a, b) => a - b)
  const last = Math.max(0, values.length - 1)
  return QUANTILES.map((q) => {
    const pos = q * last
    const lo = Math.min(Math.floor(pos), last)
    const hi = Math.min(lo + 1, last)
    const frac = pos - lo
    return (values[lo] ?? 0) * (1 - frac) + (values[hi] ?? 0) * frac
  })
}

function fitLinearForPower(
  srcQ: readonly number[],
  refQ: readonly number[],
  power: number,
): { slope: number; offset: number; loss: number } {
  const n = Math.min(srcQ.length, refQ.length)
  if (n === 0) return { slope: 1, offset: 0, loss: 0 }
  const invP = 1 / Math.max(power, 0.05)
  const zVals = new Array<number>(n)
  let meanS = 0
  let meanZ = 0
  for (let i = 0; i < n; i += 1) {
    const z = Math.pow(Math.max(refQ[i] ?? 0, 0), invP)
    zVals[i] = z
    meanS += srcQ[i] ?? 0
    meanZ += z
  }
  meanS /= n
  meanZ /= n

  let varS = 0
  let covSZ = 0
  for (let i = 0; i < n; i += 1) {
    const ds = (srcQ[i] ?? 0) - meanS
    const dz = zVals[i]! - meanZ
    varS += ds * ds
    covSZ += ds * dz
  }

  let slope = 1
  let offset = 0
  if (varS > 1e-10) {
    slope = clamp(covSZ / varS, 0.05, 10)
    offset = clamp(meanZ - slope * meanS, -1, 1)
  } else if (meanS > 1e-4) {
    slope = clamp(meanZ / meanS, 0.05, 10)
  } else {
    offset = clamp(meanZ - meanS, -1, 1)
  }

  let loss = 0
  for (let i = 0; i < n; i += 1) {
    const pred = Math.pow(Math.max((srcQ[i] ?? 0) * slope + offset, 0), power)
    const diff = pred - (refQ[i] ?? 0)
    loss += diff * diff
  }
  loss += 1e-7 * (power - 1) * (power - 1)
  return { slope, offset, loss }
}

function solveChannelSop(
  srcQ: readonly number[],
  refQ: readonly number[],
): { slope: number; offset: number; power: number } {
  const minLogP = Math.log(0.3)
  const maxLogP = Math.log(3.3)
  const steps = 32
  let bestIdx = 0
  let bestLoss = Number.POSITIVE_INFINITY
  for (let i = 0; i <= steps; i += 1) {
    const p = Math.exp(minLogP + (i / steps) * (maxLogP - minLogP))
    const { loss } = fitLinearForPower(srcQ, refQ, p)
    if (loss < bestLoss) {
      bestLoss = loss
      bestIdx = i
    }
  }
  let a = minLogP + (Math.max(0, bestIdx - 1) / steps) * (maxLogP - minLogP)
  let b = minLogP + (Math.min(steps, bestIdx + 1) / steps) * (maxLogP - minLogP)
  let c = b - INV_PHI * (b - a)
  let d = a + INV_PHI * (b - a)
  let fc = fitLinearForPower(srcQ, refQ, Math.exp(c)).loss
  let fd = fitLinearForPower(srcQ, refQ, Math.exp(d)).loss
  for (let iter = 0; iter < 20; iter += 1) {
    if (fc < fd) {
      b = d
      d = c
      fd = fc
      c = b - INV_PHI * (b - a)
      fc = fitLinearForPower(srcQ, refQ, Math.exp(c)).loss
    } else {
      a = c
      c = d
      fc = fd
      d = a + INV_PHI * (b - a)
      fd = fitLinearForPower(srcQ, refQ, Math.exp(d)).loss
    }
  }
  const bestP = clamp(Math.exp(0.5 * (a + b)), 0.25, 4)
  const { slope, offset } = fitLinearForPower(srcQ, refQ, bestP)
  return { slope, offset, power: bestP }
}

function meanChroma(samples: readonly [number, number, number][]): number {
  if (samples.length === 0) return 0
  let sum = 0
  for (const [r, g, b] of samples) {
    const y = luma709(r, g, b)
    const dr = r - y
    const dg = g - y
    const db = b - y
    sum += Math.sqrt(dr * dr + dg * dg + db * db)
  }
  return sum / samples.length
}

/**
 * Pure TypeScript mirror of `editor_engine::color_match::compute_shot_color_match_rgba8`
 * used when matching frames directly from preview `ImageData` without a native bridge round-trip.
 */
export function computeShotColorMatchFromFrames(
  source: ShotColorMatchFrame,
  reference: ShotColorMatchFrame,
): ShotColorMatchOutput {
  const src = collectSamples(source)
  const ref = collectSamples(reference)
  if (src.length === 0 || ref.length === 0) {
    return {
      slopeR: 1,
      slopeG: 1,
      slopeB: 1,
      offsetR: 0,
      offsetG: 0,
      offsetB: 0,
      powerR: 1,
      powerG: 1,
      powerB: 1,
      saturation: 1,
      sourceLumaMean: 0,
      referenceLumaMean: 0,
      sampleCount: 0,
    }
  }

  const sourceLumaMean =
    src.reduce((acc, [r, g, b]) => acc + luma709(r, g, b), 0) / src.length
  const referenceLumaMean =
    ref.reduce((acc, [r, g, b]) => acc + luma709(r, g, b), 0) / ref.length

  const solved = [0, 1, 2].map((ch) => {
    const sVals = src.map((px) => px[ch]!)
    const rVals = ref.map((px) => px[ch]!)
    return solveChannelSop(sortedQuantiles(sVals), sortedQuantiles(rVals))
  })

  const [rSop, gSop, bSop] = [solved[0]!, solved[1]!, solved[2]!]
  const sopSrc: Array<[number, number, number]> = src.map(([r, g, b]) => [
    Math.pow(Math.max(r * rSop.slope + rSop.offset, 0), rSop.power),
    Math.pow(Math.max(g * gSop.slope + gSop.offset, 0), gSop.power),
    Math.pow(Math.max(b * bSop.slope + bSop.offset, 0), bSop.power),
  ])
  const chromaSop = meanChroma(sopSrc)
  const chromaRef = meanChroma(ref)
  let saturation = 1
  if (chromaSop > 0.01 && chromaRef > 0.01) {
    const raw = clamp(chromaRef / chromaSop, 0.25, 2.5)
    saturation = Math.abs(raw - 1) < 0.015 ? 1 : raw
  }

  return {
    slopeR: round4(rSop.slope),
    slopeG: round4(gSop.slope),
    slopeB: round4(bSop.slope),
    offsetR: round4(rSop.offset),
    offsetG: round4(gSop.offset),
    offsetB: round4(bSop.offset),
    powerR: round4(rSop.power),
    powerG: round4(gSop.power),
    powerB: round4(bSop.power),
    saturation: round4(saturation),
    sourceLumaMean: round4(sourceLumaMean),
    referenceLumaMean: round4(referenceLumaMean),
    sampleCount: src.length,
  }
}

export function shotColorMatchToParams(
  result: ShotColorMatchOutput,
): Record<string, number> {
  return {
    slopeR: result.slopeR,
    slopeG: result.slopeG,
    slopeB: result.slopeB,
    offsetR: result.offsetR,
    offsetG: result.offsetG,
    offsetB: result.offsetB,
    powerR: result.powerR,
    powerG: result.powerG,
    powerB: result.powerB,
    saturation: result.saturation,
    lift: 0,
    gamma: 1,
    gain: 1,
  }
}
