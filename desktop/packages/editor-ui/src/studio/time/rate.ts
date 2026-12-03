export interface Rate {
  readonly num: number
  readonly den: number
}

export const RATES = [
  { num: 24000, den: 1001 },
  { num: 24, den: 1 },
  { num: 25, den: 1 },
  { num: 30000, den: 1001 },
  { num: 30, den: 1 },
  { num: 50, den: 1 },
  { num: 60000, den: 1001 },
  { num: 60, den: 1 },
] as const satisfies readonly Rate[]

export const LEGACY_RATES = [
  { num: 120, den: 1 },
  { num: 240, den: 1 },
] as const satisfies readonly Rate[]

const RELATIVE_TOLERANCE = 1e-12

const DECIMAL_NAMES: readonly { readonly value: number; readonly rate: Rate }[] = [
  { value: 23.976, rate: { num: 24000, den: 1001 } },
  { value: 29.97, rate: { num: 30000, den: 1001 } },
  { value: 47.952, rate: { num: 48000, den: 1001 } },
  { value: 59.94, rate: { num: 60000, den: 1001 } },
  { value: 119.88, rate: { num: 120000, den: 1001 } },
]

const KNOWN_RATES: readonly Rate[] = [
  ...RATES,
  ...LEGACY_RATES,
  { num: 48000, den: 1001 },
  { num: 120000, den: 1001 },
]

const MICRO = 1_000_000

function greatestCommonDivisor(a: number, b: number): number {
  let left = a
  let right = b
  while (right !== 0) {
    const remainder = left % right
    left = right
    right = remainder
  }
  return left
}

function reduceFraction(rate: Rate): Rate {
  const divisor = greatestCommonDivisor(rate.num, rate.den)
  return divisor === 1 ? rate : { num: rate.num / divisor, den: rate.den / divisor }
}

function normalizeRate(rate: Rate): Rate {
  const { num, den } = rate
  if (!Number.isSafeInteger(num) || !Number.isSafeInteger(den) || num <= 0 || den <= 0) {
    throw new RangeError(`toRate: ${num}/${den} is not a rate of positive integers`)
  }
  return reduceFraction(rate)
}

export function rateValue(rate: Rate): number {
  return rate.num / rate.den
}

export function toRate(value: Rate | number): Rate {
  if (typeof value !== 'number') {
    return normalizeRate(value)
  }
  if (!Number.isFinite(value) || value <= 0) {
    throw new RangeError(`toRate: ${value} is not a positive finite frame rate`)
  }
  for (const known of KNOWN_RATES) {
    const exact = rateValue(known)
    if (Math.abs(value - exact) <= RELATIVE_TOLERANCE * exact) {
      return known
    }
  }
  for (const named of DECIMAL_NAMES) {
    if (value === named.value) {
      return named.rate
    }
  }
  const numerator = Math.round(value * MICRO)
  if (!Number.isSafeInteger(numerator) || numerator < 1) {
    throw new RangeError(`toRate: ${value} cannot be expressed in millionths of a frame rate`)
  }
  return reduceFraction({ num: numerator, den: MICRO })
}

export function ratesEqual(a: Rate, b: Rate): boolean {
  return a.num * b.den === b.num * a.den
}

export function frameToSeconds(rate: Rate, frame: number): number {
  return (frame * rate.den) / rate.num
}

export function secondsToFrame(rate: Rate, seconds: number): number {
  return Math.round((seconds * rate.num) / rate.den)
}

export function formatRate(rate: Rate): string {
  const value = rateValue(rate)
  if (Number.isInteger(value)) {
    return `${value}`
  }
  return value.toFixed(3).replace(/0+$/, '').replace(/\.$/, '')
}
