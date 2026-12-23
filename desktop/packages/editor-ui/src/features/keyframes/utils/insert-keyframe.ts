import type { BezierControlPoints, EasingConfig, EasingType } from '@/types/keyframe'
import { DEFAULT_BEZIER_POINTS } from '@/types/keyframe'
import { getBezierPresetForEasing } from './easing-presets'

interface EasedKeyframe {
  readonly id: string
  readonly frame: number
  readonly easing: EasingType
  readonly easingConfig?: EasingConfig
  readonly temporalEase?: unknown
  readonly spatial?: unknown
}

type Easing = Pick<EasedKeyframe, 'easing' | 'easingConfig'>

/** Below this share of the segment's change, one side of the cut has no shape left to scale. */
const MIN_PROGRESS_SHARE = 1e-3

function bezierOf({ easing, easingConfig }: Easing): BezierControlPoints | null {
  if (easing === 'cubic-bezier') return easingConfig?.bezier ?? DEFAULT_BEZIER_POINTS
  if (easing === 'linear' || easing === 'hold' || easing === 'spring') return null
  return easingConfig?.type === 'cubic-bezier' && easingConfig.bezier
    ? easingConfig.bezier
    : getBezierPresetForEasing(easing)
}

function curveTimeAt(progress: number, p: BezierControlPoints): number {
  let low = 0
  let high = 1
  for (let i = 0; i < 48; i += 1) {
    const u = (low + high) / 2
    const x = 3 * (1 - u) ** 2 * u * p.x1 + 3 * (1 - u) * u ** 2 * p.x2 + u ** 3
    if (x < progress) low = u
    else high = u
  }
  return (low + high) / 2
}

function bezierEasing(x1: number, y1: number, x2: number, y2: number): Easing {
  const unit = (value: number) => Math.min(1, Math.max(0, value))
  return {
    easing: 'cubic-bezier',
    easingConfig: { type: 'cubic-bezier', bezier: { x1: unit(x1), y1, x2: unit(x2), y2 } },
  }
}

/**
 * The easing of both halves of a segment cut at `progress` (0..1 of its length), so a key added
 * on the curve leaves the motion as it was. `null` when the segment has no curve to cut.
 */
export function splitEasing(from: Easing, progress: number): { left: Easing; right: Easing } | null {
  if (progress <= 0 || progress >= 1) return null
  if (from.easing === 'hold') return { left: { easing: 'hold' }, right: { easing: 'hold' } }
  const p = bezierOf(from)
  if (!p) return null

  const u = curveTimeAt(progress, p)
  const mix = (a: number, b: number) => a + (b - a) * u
  const cut = (c1: number, c2: number) => {
    const a = mix(0, c1)
    const b = mix(c1, c2)
    const c = mix(c2, 1)
    const ab = mix(a, b)
    const bc = mix(b, c)
    return { a, ab, at: mix(ab, bc), bc, c }
  }
  const x = cut(p.x1, p.x2)
  const y = cut(p.y1, p.y2)
  if (Math.abs(y.at) < MIN_PROGRESS_SHARE || Math.abs(1 - y.at) < MIN_PROGRESS_SHARE) return null

  const restX = 1 - x.at
  const restY = 1 - y.at
  return {
    left: bezierEasing(x.a / x.at, y.a / y.at, x.ab / x.at, y.ab / y.at),
    right: bezierEasing(
      (x.bc - x.at) / restX,
      (y.bc - y.at) / restY,
      (x.c - x.at) / restX,
      (y.c - y.at) / restY,
    ),
  }
}

/**
 * Puts `added` in a lane sorted by frame. A key already at that frame gives way but keeps its
 * identity. Without a chosen easing the new key continues the curve it lands on.
 */
export function insertKeyframe<T extends EasedKeyframe>(
  lane: readonly T[],
  added: T,
  easingChosen: boolean,
): T[] {
  if (lane.some((key) => key.frame === added.frame)) {
    return lane.map((key) => {
      if (key.frame !== added.frame) return key
      const kept = easingChosen ? null : { easing: key.easing, easingConfig: key.easingConfig }
      return { ...key, ...added, ...kept, id: key.id }
    })
  }

  const sorted = [...lane, added].sort((left, right) => left.frame - right.frame)
  const index = sorted.indexOf(added)
  const before = sorted[index - 1]
  const after = sorted[index + 1]
  if (easingChosen || !before || !after) return sorted
  // Speed and influence handles, and curved paths, are not described by the easing alone.
  if (before.temporalEase || after.temporalEase || before.spatial || after.spatial) return sorted

  const halves = splitEasing(before, (added.frame - before.frame) / (after.frame - before.frame))
  if (!halves) return sorted
  sorted[index - 1] = { ...before, easingConfig: undefined, ...halves.left }
  sorted[index] = { ...added, easingConfig: undefined, ...halves.right }
  return sorted
}
