import type { AudioAutomationPoint } from '@/types/audio'
import type {
  BezierControlPoints,
  EasingConfig,
  EasingType,
  SpringParameters,
} from '@/types/keyframe'
import { clamp, dbToFaderFraction, type AutomationLane } from './mixer-model'

/** Vertical inset (px) of a lane drawn over a track row, so its extremes stay visible. */
export const LANE_INSET_PX = 3

const DEFAULT_BEZIER: BezierControlPoints = { x1: 0.42, y1: 0, x2: 0.58, y2: 1 }
const DEFAULT_SPRING: SpringParameters = { tension: 170, friction: 26, mass: 1 }
const MIN_SPRING_PARAM = 1e-4

export interface LanePath {
  /** Polyline points `x,y` from the first keyframe to the last. */
  points: string
  firstX: number
  firstY: number
  lastX: number
  lastY: number
}

/** Where a lane value sits on the row's height: volume on the fader taper, pan with centre in the middle. */
export function laneFraction(lane: AutomationLane, value: number): number {
  return lane === 'volume' ? dbToFaderFraction(value) : (clamp(value, -1, 1) + 1) / 2
}

/** Cubic bezier timing curve matching `editor-core/src/keyframes.rs::cubic_bezier`. */
function cubicBezier(t: number, p: BezierControlPoints): number {
  if (!Number.isFinite(t) || t <= 0) return 0
  if (t >= 1) return 1
  const x1 = clamp(p.x1, 0, 1)
  const x2 = clamp(p.x2, 0, 1)
  const cx = 3 * x1
  const bx = 3 * (x2 - x1) - cx
  const ax = 1 - cx - bx
  const cy = 3 * p.y1
  const by = 3 * (p.y2 - p.y1) - cy
  const ay = 1 - cy - by

  const sampleX = (u: number) => ((ax * u + bx) * u + cx) * u
  const sampleDx = (u: number) => (3 * ax * u + 2 * bx) * u + cx

  let lo = 0
  let hi = 1
  let curve = t
  let converged = false
  for (let i = 0; i < 8; i += 1) {
    const dx = sampleX(curve) - t
    const slope = sampleDx(curve)
    if (Math.abs(dx) < 1e-6 && Math.abs(slope) >= 1e-2) {
      converged = true
      break
    }
    if (dx < 0) lo = curve
    else hi = curve
    if (Math.abs(slope) < 1e-6) break
    const next = curve - dx / slope
    if (next <= lo || next >= hi) break
    curve = next
  }
  if (!converged) {
    curve = 0.5 * (lo + hi)
    for (let i = 0; i < 64; i += 1) {
      const dx = sampleX(curve) - t
      const slope = sampleDx(curve)
      if ((Math.abs(dx) < 1e-12 && Math.abs(slope) >= 1e-2) || hi - lo < 1e-12) break
      if (dx < 0) lo = curve
      else hi = curve
      if (hi - lo < 1e-12) {
        curve = 0.5 * (lo + hi)
        break
      }
      if (Math.abs(slope) >= 1e-6) {
        const next = curve - dx / slope
        curve = next > lo && next < hi ? next : 0.5 * (lo + hi)
      } else {
        curve = 0.5 * (lo + hi)
      }
    }
  }
  return ((ay * curve + by) * curve + cy) * curve
}

/** Spring timing curve matching `editor-core/src/keyframes.rs::spring`. */
function springEasing(t: number, s: SpringParameters): number {
  if (!Number.isFinite(t) || t <= 0) return 0
  if (t >= 1) return 1
  const tension = Number.isFinite(s.tension)
    ? Math.max(s.tension, MIN_SPRING_PARAM)
    : DEFAULT_SPRING.tension
  const friction = Number.isFinite(s.friction) ? Math.max(s.friction, 0) : DEFAULT_SPRING.friction
  const mass = Number.isFinite(s.mass) ? Math.max(s.mass, MIN_SPRING_PARAM) : DEFAULT_SPRING.mass
  const omega0 = Math.sqrt(tension / mass)
  const zeta = friction / (2 * Math.sqrt(tension * mass))
  let value: number
  if (zeta < 1e-6) {
    value = 1 - Math.cos(2.5 * Math.PI * t)
  } else if (Math.abs(zeta - 1) < 1e-6) {
    const st = t * (4 / omega0)
    value = 1 - Math.exp(-omega0 * st) * (1 + omega0 * st)
  } else if (zeta < 1) {
    const st = t * (4 / (zeta * omega0))
    const omegaD = omega0 * Math.sqrt(1 - zeta * zeta)
    value =
      1 -
      Math.exp(-zeta * omega0 * st) *
        (Math.cos(omegaD * st) + ((zeta * omega0) / omegaD) * Math.sin(omegaD * st))
  } else {
    const root = Math.sqrt(zeta * zeta - 1)
    const s1 = -omega0 * (zeta - root)
    const s2 = -omega0 * (zeta + root)
    const st = t * (4 / -s1)
    value = 1 - (s2 * Math.exp(s1 * st) - s1 * Math.exp(s2 * st)) / (s2 - s1)
  }
  return Number.isFinite(value) ? value : 1
}

function evalBasicEasing(t: number, easing: EasingType): number {
  switch (easing) {
    case 'linear':
      return t
    case 'ease-in':
      return t * t
    case 'ease-out':
      return t * (2 - t)
    case 'ease-in-out':
      return t < 0.5 ? 2 * t * t : -1 + (4 - 2 * t) * t
    case 'hold':
      return 0
    case 'cubic-bezier':
      return cubicBezier(t, DEFAULT_BEZIER)
    case 'spring':
      return springEasing(t, DEFAULT_SPRING)
  }
}

/**
 * Evaluates a segment's easing curve at normalized `progress` in `[0, 1]`, matching Rust's
 * `editor-core/src/audio/mixer.rs::LaneCursor` (`editor-core/src/keyframes.rs::interpolate`).
 */
export function applyAutomationEasing(
  progress: number,
  easing: EasingType,
  config?: EasingConfig,
): number {
  const t = Number.isFinite(progress) ? clamp(progress, 0, 1) : 0
  if (!config) return evalBasicEasing(t, easing)
  switch (config.type) {
    case 'cubic-bezier':
      return cubicBezier(t, config.bezier ?? DEFAULT_BEZIER)
    case 'spring':
      return springEasing(t, config.spring ?? DEFAULT_SPRING)
    default:
      return evalBasicEasing(t, config.type)
  }
}

/**
 * The lane as drawn over a track row: eased curves matching Rust's automation evaluator between
 * keyframes (a `hold` keyframe steps at the next one; `linear` segments stay straight), flat before
 * the first and after the last. `null` for an empty lane.
 */
export function buildLanePath(
  lane: AutomationLane,
  keyframes: readonly AudioAutomationPoint[],
  frameToPixels: (frame: number) => number,
  height: number,
): LanePath | null {
  if (keyframes.length === 0) return null
  const span = Math.max(0, height - LANE_INSET_PX * 2)
  const y = (value: number) => LANE_INSET_PX + (1 - laneFraction(lane, value)) * span
  const sorted = [...keyframes].sort((a, b) => a.frame - b.frame)
  const coords: string[] = []
  sorted.forEach((point, i) => {
    const x = frameToPixels(point.frame)
    const previous = sorted[i - 1]
    if (previous) {
      const effectiveEasing = previous.easingConfig?.type ?? previous.easing
      if (effectiveEasing === 'hold') {
        coords.push(`${x.toFixed(1)},${y(previous.value).toFixed(1)}`)
      } else if (
        effectiveEasing !== 'linear' &&
        point.frame > previous.frame &&
        point.value !== previous.value
      ) {
        const prevX = frameToPixels(previous.frame)
        const dx = Math.abs(x - prevX)
        if (dx >= 2) {
          const minSteps = effectiveEasing === 'spring' ? 16 : 8
          const maxSteps = effectiveEasing === 'spring' ? 96 : 64
          let steps = Math.max(minSteps, Math.min(maxSteps, Math.ceil(dx / 4)))
          if (steps % 2 !== 0) steps += 1
          const frameSpan = point.frame - previous.frame
          const valueSpan = point.value - previous.value
          for (let step = 1; step < steps; step += 1) {
            const t = step / steps
            const sampleX = frameToPixels(previous.frame + frameSpan * t)
            const eased = applyAutomationEasing(t, previous.easing, previous.easingConfig)
            const sampleY = y(previous.value + valueSpan * eased)
            coords.push(`${sampleX.toFixed(1)},${sampleY.toFixed(1)}`)
          }
        }
      }
    }
    coords.push(`${x.toFixed(1)},${y(point.value).toFixed(1)}`)
  })
  const first = sorted[0]
  const last = sorted[sorted.length - 1]
  if (!first || !last) return null
  return {
    points: coords.join(' '),
    firstX: frameToPixels(first.frame),
    firstY: y(first.value),
    lastX: frameToPixels(last.frame),
    lastY: y(last.value),
  }
}
