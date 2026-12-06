import type {
  EasingType,
  EasingConfig,
  BezierControlPoints,
  SpringParameters,
} from '@/types/keyframe'
import { DEFAULT_BEZIER_POINTS, DEFAULT_SPRING_PARAMS } from '@/types/keyframe'

function linear(t: number): number {
  return t
}

function hold(_t: number): number {
  return 0
}

export function easeIn(t: number): number {
  return t * t
}

export function easeOut(t: number): number {
  return t * (2 - t)
}

export function easeInOut(t: number): number {
  return t < 0.5 ? 2 * t * t : -1 + (4 - 2 * t) * t
}

export function cubicBezier(t: number, points: BezierControlPoints): number {
  if (t <= 0) return 0
  if (t >= 1) return 1

  const x1 = Math.max(0, Math.min(1, points.x1))
  const x2 = Math.max(0, Math.min(1, points.x2))
  const { y1, y2 } = points

  const cx = 3 * x1
  const bx = 3 * (x2 - x1) - cx
  const ax = 1 - cx - bx

  const cy = 3 * y1
  const by = 3 * (y2 - y1) - cy
  const ay = 1 - cy - by

  let lo = 0
  let hi = 1
  let tCurve = t
  for (let i = 0; i < 64; i++) {
    const xCalc = ((ax * tCurve + bx) * tCurve + cx) * tCurve
    const dx = xCalc - t
    if (Math.abs(dx) < 1e-7) break

    if (dx < 0) lo = tCurve
    else hi = tCurve

    if (hi - lo < 1e-9) {
      tCurve = 0.5 * (lo + hi)
      break
    }

    const dxdt = (3 * ax * tCurve + 2 * bx) * tCurve + cx
    const next = Math.abs(dxdt) >= 1e-6 ? tCurve - dx / dxdt : Number.NaN
    if (next > lo && next < hi) {
      tCurve = next
    } else {
      tCurve = 0.5 * (lo + hi)
    }
  }

  return ((ay * tCurve + by) * tCurve + cy) * tCurve
}

function springEasing(t: number, params: SpringParameters): number {
  const { tension, friction, mass } = params

  if (t <= 0) return 0
  if (t >= 1) return 1
  if (!Number.isFinite(tension) || !Number.isFinite(friction) || !Number.isFinite(mass)) {
    return t
  }

  const safeTension = Math.max(1e-6, tension)
  const safeMass = Math.max(1e-6, mass)
  const safeFriction = Math.max(0, friction)

  const omega0 = Math.sqrt(safeTension / safeMass)
  const zeta = safeFriction / (2 * Math.sqrt(safeTension * safeMass))

  let value: number
  if (zeta <= 1e-6) {
    const settleTime = 4 / omega0
    const scaledT = t * settleTime
    value = 1 - Math.cos(omega0 * scaledT)
  } else if (zeta < 1 - 1e-6) {
    const settleTime = 4 / (zeta * omega0)
    const scaledT = t * settleTime
    const omegaD = omega0 * Math.sqrt(1 - zeta * zeta)
    value =
      1 -
      Math.exp(-zeta * omega0 * scaledT) *
        (Math.cos(omegaD * scaledT) + ((zeta * omega0) / omegaD) * Math.sin(omegaD * scaledT))
  } else if (zeta <= 1 + 1e-6) {
    const settleTime = 4 / omega0
    const scaledT = t * settleTime
    value = 1 - Math.exp(-omega0 * scaledT) * (1 + omega0 * scaledT)
  } else {
    const s1 = -omega0 * (zeta - Math.sqrt(zeta * zeta - 1))
    const s2 = -omega0 * (zeta + Math.sqrt(zeta * zeta - 1))
    const settleTime = 4 / -s1
    const scaledT = t * settleTime
    value = 1 - (s2 * Math.exp(s1 * scaledT) - s1 * Math.exp(s2 * scaledT)) / (s2 - s1)
  }

  return Number.isFinite(value) ? value : t
}

const easingFunctions: Record<EasingType, (t: number) => number> = {
  linear,
  'ease-in': easeIn,
  'ease-out': easeOut,
  'ease-in-out': easeInOut,
  hold,
  'cubic-bezier': (t) => cubicBezier(t, DEFAULT_BEZIER_POINTS),
  spring: (t) => springEasing(t, DEFAULT_SPRING_PARAMS),
}

function getEasingFunction(type: EasingType): (t: number) => number {
  return easingFunctions[type] ?? linear
}

export function applyEasing(t: number, type: EasingType): number {
  const clampedT = Math.max(0, Math.min(1, t))
  return getEasingFunction(type)(clampedT)
}

export function applyEasingConfig(t: number, config: EasingConfig): number {
  const clampedT = Math.max(0, Math.min(1, t))

  switch (config.type) {
    case 'cubic-bezier':
      return cubicBezier(clampedT, config.bezier ?? DEFAULT_BEZIER_POINTS)
    case 'spring':
      return springEasing(clampedT, config.spring ?? DEFAULT_SPRING_PARAMS)
    default:
      return getEasingFunction(config.type)(clampedT)
  }
}
