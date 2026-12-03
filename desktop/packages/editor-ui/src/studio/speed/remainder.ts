import {
  compareFractions,
  fraction,
  nearestFraction,
  ZERO_FRACTION,
  type Fraction,
} from '@/studio/time'

export interface SourceRemainder {
  readonly num: number
  readonly den: number
}

export const LEGACY_REMAINDER_DENOMINATOR = 1_000_000

const ONE: Fraction = fraction(1)
const MAX_SAFE = BigInt(Number.MAX_SAFE_INTEGER)

export function toSourceRemainder(value: Fraction): SourceRemainder | undefined {
  if (compareFractions(value, ZERO_FRACTION) < 0 || compareFractions(value, ONE) >= 0) {
    throw new RangeError('toSourceRemainder: a remainder must be within [0, 1)')
  }
  const fitting = value.den > MAX_SAFE ? nearestFraction(value, MAX_SAFE) : value
  if (fitting.num === BigInt(0) || fitting.num === fitting.den) return undefined
  return { num: Number(fitting.num), den: Number(fitting.den) }
}

export function remainderFraction(value: SourceRemainder | undefined): Fraction {
  return value === undefined ? ZERO_FRACTION : fraction(value.num, value.den)
}

export function sourceRemainderValue(value: SourceRemainder | undefined): number {
  return value === undefined ? 0 : value.num / value.den
}

export function normalizeSourceRemainder(value: unknown): SourceRemainder | undefined {
  if (typeof value === 'number') return legacyRemainder(value)
  const parts = fractionParts(value)
  if (parts === undefined || parts.den <= 0 || parts.num < 0 || parts.num >= parts.den) {
    return undefined
  }
  return toSourceRemainder(fraction(parts.num, parts.den))
}

function legacyRemainder(value: number): SourceRemainder | undefined {
  if (!Number.isFinite(value) || value < 0) return undefined
  const part = value - Math.floor(value)
  if (part === 0) return undefined
  const read = nearestFraction(part, LEGACY_REMAINDER_DENOMINATOR)
  if (read.num === BigInt(0) || read.num === read.den) return undefined
  return { num: Number(read.num), den: Number(read.den) }
}

function fractionParts(value: unknown): { num: number; den: number } | undefined {
  if (typeof value !== 'object' || value === null) return undefined
  const { num, den } = value as { num?: unknown; den?: unknown }
  if (!Number.isSafeInteger(num) || !Number.isSafeInteger(den)) return undefined
  return { num: num as number, den: den as number }
}
