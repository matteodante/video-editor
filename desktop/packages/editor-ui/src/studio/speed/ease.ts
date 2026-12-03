import { fraction, type Fraction } from '@/studio/time'

export type SpeedEase = 'linear' | 'smooth' | 'ease-in' | 'ease-out'

export const SPEED_EASES: readonly SpeedEase[] = ['linear', 'smooth', 'ease-in', 'ease-out']

export function isSpeedEase(value: unknown): value is SpeedEase {
  return typeof value === 'string' && (SPEED_EASES as readonly string[]).includes(value)
}

export interface SpeedEaseSlice {
  readonly offset: number
  readonly length: number
  readonly from: number
  readonly to: number
}

export function easeValue(ease: SpeedEase, x: number): number {
  switch (ease) {
    case 'linear':
      return x
    case 'smooth':
      return x * x * (3 - 2 * x)
    case 'ease-in':
      return x * x
    case 'ease-out':
      return x * (2 - x)
  }
}

export function easeIntegral(ease: SpeedEase, x: number): number {
  switch (ease) {
    case 'linear':
      return (x * x) / 2
    case 'smooth':
      return x * x * x * (1 - x / 2)
    case 'ease-in':
      return (x * x * x) / 3
    case 'ease-out':
      return x * x * (1 - x / 3)
  }
}

export function exactEaseValue(ease: SpeedEase, t: number, length: number): Fraction {
  const u = BigInt(t)
  const l = BigInt(length)
  switch (ease) {
    case 'linear':
      return fraction(u, l)
    case 'smooth':
      return fraction(u * u * (3n * l - 2n * u), l * l * l)
    case 'ease-in':
      return fraction(u * u, l * l)
    case 'ease-out':
      return fraction(u * (2n * l - u), l * l)
  }
}

export function exactEaseArea(ease: SpeedEase, t: number, length: number): Fraction {
  const u = BigInt(t)
  const l = BigInt(length)
  switch (ease) {
    case 'linear':
      return fraction(u * u, 2n * l)
    case 'smooth':
      return fraction(u * u * u * (2n * l - u), 2n * l * l * l)
    case 'ease-in':
      return fraction(u * u * u, 3n * l * l)
    case 'ease-out':
      return fraction(u * u * (3n * l - u), 3n * l * l)
  }
}
