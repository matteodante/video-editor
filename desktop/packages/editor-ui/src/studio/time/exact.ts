import type { Rate } from './rate'

export interface Fraction {
  readonly num: bigint
  readonly den: bigint
}

export const MAX_SPEED_DENOMINATOR = 2 ** 23

const ZERO_BIG = BigInt(0)
const ONE_BIG = BigInt(1)
const TWO_BIG = BigInt(2)

function gcd(a: bigint, b: bigint): bigint {
  let left = a < ZERO_BIG ? -a : a
  let right = b < ZERO_BIG ? -b : b
  while (right !== ZERO_BIG) {
    const remainder = left % right
    left = right
    right = remainder
  }
  return left
}

function toBig(value: bigint | number, name: string): bigint {
  if (typeof value === 'bigint') return value
  if (!Number.isSafeInteger(value)) {
    throw new RangeError(`fraction: ${name} must be a safe integer, got ${value}`)
  }
  return BigInt(value)
}

export function fraction(num: bigint | number, den: bigint | number = ONE_BIG): Fraction {
  let n = toBig(num, 'num')
  let d = toBig(den, 'den')
  if (d === ZERO_BIG) throw new RangeError('fraction: den must not be 0')
  if (d < ZERO_BIG) {
    n = -n
    d = -d
  }
  const divisor = gcd(n, d)
  return divisor === ONE_BIG || divisor === ZERO_BIG
    ? { num: n, den: d }
    : { num: n / divisor, den: d / divisor }
}

export const ZERO_FRACTION: Fraction = { num: ZERO_BIG, den: ONE_BIG }

export function addFractions(a: Fraction, b: Fraction): Fraction {
  if (a.den === b.den) return fraction(a.num + b.num, a.den)
  return fraction(a.num * b.den + b.num * a.den, a.den * b.den)
}

export function subtractFractions(a: Fraction, b: Fraction): Fraction {
  if (a.den === b.den) return fraction(a.num - b.num, a.den)
  return fraction(a.num * b.den - b.num * a.den, a.den * b.den)
}

export function multiplyFractions(a: Fraction, b: Fraction): Fraction {
  return fraction(a.num * b.num, a.den * b.den)
}

export function divideFractions(a: Fraction, b: Fraction): Fraction {
  if (b.num === ZERO_BIG) throw new RangeError('divideFractions: division by 0')
  return fraction(a.num * b.den, a.den * b.num)
}

export function compareFractions(a: Fraction, b: Fraction): -1 | 0 | 1 {
  const left = a.num * b.den
  const right = b.num * a.den
  return left < right ? -1 : left > right ? 1 : 0
}

export function floorFraction(value: Fraction): bigint {
  const quotient = value.num / value.den
  return value.num < ZERO_BIG && quotient * value.den !== value.num ? quotient - ONE_BIG : quotient
}

export function ceilFraction(value: Fraction): bigint {
  return -floorFraction({ num: -value.num, den: value.den })
}

export function fractionalPart(value: Fraction): Fraction {
  return fraction(value.num - floorFraction(value) * value.den, value.den)
}

export function fractionToNumber(value: Fraction): number {
  const limit = BigInt(Number.MAX_SAFE_INTEGER)
  const magnitude = value.num < ZERO_BIG ? -value.num : value.num
  if (magnitude <= limit && value.den <= limit) return Number(value.num) / Number(value.den)
  const shift = 64 - (magnitude.toString(2).length - value.den.toString(2).length)
  const scaled =
    shift >= 0
      ? (magnitude << BigInt(shift)) / value.den
      : magnitude / (value.den << BigInt(-shift))
  const result = Number(scaled) * 2 ** -shift
  return value.num < ZERO_BIG ? -result : result
}

function dyadicFraction(value: number): Fraction {
  let scaled = value
  let exponent = 0
  while (!Number.isInteger(scaled)) {
    scaled *= 2
    exponent += 1
  }
  return fraction(BigInt(scaled), TWO_BIG ** BigInt(exponent))
}

interface ConvergentWalk {
  readonly previous: Fraction
  readonly current: Fraction
  readonly settled: boolean
}

function walkConvergents(
  value: Fraction,
  maxDenominator: bigint,
  stopAtDouble: number | undefined,
): ConvergentWalk {
  let previous: Fraction = { num: ZERO_BIG, den: ONE_BIG }
  let current: Fraction = { num: ONE_BIG, den: ZERO_BIG }
  let numerator = value.num
  let denominator = value.den
  while (denominator !== ZERO_BIG) {
    const term = numerator / denominator
    const next = { num: previous.num + term * current.num, den: previous.den + term * current.den }
    if (next.den > maxDenominator) return { previous, current, settled: false }
    previous = current
    current = next
    const rest = numerator - term * denominator
    numerator = denominator
    denominator = rest
    if (stopAtDouble !== undefined && Number(current.num) / Number(current.den) === stopAtDouble) {
      return { previous, current, settled: true }
    }
  }
  return { previous, current, settled: true }
}

function absoluteFraction(value: Fraction): Fraction {
  return value.num < ZERO_BIG ? { num: -value.num, den: value.den } : value
}

function nearerBound(value: Fraction, walk: ConvergentWalk, maxDenominator: bigint): Fraction {
  const { previous, current } = walk
  const steps = (maxDenominator - previous.den) / current.den
  const semi = fraction(previous.num + steps * current.num, previous.den + steps * current.den)
  const convergent = fraction(current.num, current.den)
  const semiError = absoluteFraction(subtractFractions(semi, value))
  const convergentError = absoluteFraction(subtractFractions(convergent, value))
  return compareFractions(convergentError, semiError) <= 0 ? convergent : semi
}

function boundedFraction(value: Fraction, maxDenominator: bigint, stopAtDouble?: number): Fraction {
  if (value.num < ZERO_BIG) throw new RangeError('nearestFraction: value must be >= 0')
  if (value.den <= maxDenominator && stopAtDouble === undefined) return value
  const walk = walkConvergents(value, maxDenominator, stopAtDouble)
  if (walk.settled) return fraction(walk.current.num, walk.current.den)
  return nearerBound(value, walk, maxDenominator)
}

export function nearestFraction(
  value: number | Fraction,
  maxDenominator: number | bigint,
): Fraction {
  const bound = toBig(maxDenominator, 'maxDenominator')
  if (bound < ONE_BIG) throw new RangeError('nearestFraction: maxDenominator must be >= 1')
  if (typeof value === 'number') {
    if (!Number.isFinite(value) || value < 0) {
      throw new RangeError(`nearestFraction: value must be a finite number >= 0, got ${value}`)
    }
    return boundedFraction(dyadicFraction(value), bound, value)
  }
  return boundedFraction(value, bound)
}

const speedFractions = new Map<number, Fraction>()

const SPEED_CACHE_LIMIT = 4_096

export function exactSpeed(value: number): Fraction {
  if (!Number.isFinite(value) || value <= 0) {
    throw new RangeError(`exactSpeed: speed must be a finite number > 0, got ${value}`)
  }
  const cached = speedFractions.get(value)
  if (cached !== undefined) return cached
  const result = nearestFraction(value, MAX_SPEED_DENOMINATOR)
  if (speedFractions.size >= SPEED_CACHE_LIMIT) speedFractions.clear()
  speedFractions.set(value, result)
  return result
}

export function rateRatio(sourceRate: Rate, projectRate: Rate): Fraction {
  return fraction(
    BigInt(sourceRate.num) * BigInt(projectRate.den),
    BigInt(sourceRate.den) * BigInt(projectRate.num),
  )
}

export function floorScaledFrames(
  frames: number,
  speed: Fraction,
  sourceRate: Rate,
  projectRate: Rate,
): number {
  const speedNum = Number(speed.num)
  const speedDen = Number(speed.den)
  const numerator = frames * speedNum * sourceRate.num * projectRate.den
  const denominator = speedDen * sourceRate.den * projectRate.num
  if (Math.abs(numerator) <= Number.MAX_SAFE_INTEGER && denominator <= Number.MAX_SAFE_INTEGER) {
    return Math.floor(numerator / denominator)
  }
  return Number(
    floorFraction(
      fraction(
        BigInt(frames) * speed.num * BigInt(sourceRate.num) * BigInt(projectRate.den),
        speed.den * BigInt(sourceRate.den) * BigInt(projectRate.num),
      ),
    ),
  )
}
