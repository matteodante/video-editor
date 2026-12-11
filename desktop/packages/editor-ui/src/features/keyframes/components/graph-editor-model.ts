import type {
  BezierControlPoints,
  EasingConfig,
  EasingType,
  Keyframe,
  TemporalEase,
  TemporalEaseHandle,
  VectorKeyframe,
} from '@/types/keyframe'

export type GraphEditorMode = 'value' | 'speed'

export type HandleLinkMode = 'locked' | 'broken'

export interface NormalizedEaseCurve {
  readonly sourceEasing: EasingType
  readonly bezier: BezierControlPoints
  readonly incomingInfluence: number
  readonly outgoingInfluence: number
  /** Incoming velocity relative to segment average speed (1.0 = linear average). */
  readonly incomingSpeedRatio: number
  /** Outgoing velocity relative to segment average speed (1.0 = linear average). */
  readonly outgoingSpeedRatio: number
  readonly linkMode: HandleLinkMode
}

export interface ScalarEaseUpdate {
  readonly keyframeId: string
  readonly easing: EasingType
  readonly easingConfig?: EasingConfig
}

export interface VectorEaseUpdate {
  readonly keyframeId: string
  readonly temporalEase: TemporalEase
}

export const DEFAULT_TEMPORAL_INFLUENCE = 100 / 3

const PRESET_BEZIERS: Record<Exclude<EasingType, 'hold' | 'cubic-bezier' | 'spring'>, BezierControlPoints> = {
  linear: { x1: 0.33, y1: 0.33, x2: 0.67, y2: 0.67 },
  'ease-in': { x1: 0.42, y1: 0.0, x2: 1.0, y2: 1.0 },
  'ease-out': { x1: 0.0, y1: 0.0, x2: 0.58, y2: 1.0 },
  'ease-in-out': { x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 },
}

export function clampInfluence(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_TEMPORAL_INFLUENCE
  return Math.max(0.1, Math.min(100, value))
}

export function clampSpeed(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.max(0, value)
}

export function clampUnitX(x: number): number {
  if (!Number.isFinite(x)) return 0.5
  return Math.max(0, Math.min(1, x))
}

export function resolveScalarBezier(
  easing: EasingType,
  config?: EasingConfig,
): BezierControlPoints {
  if (config?.type === 'cubic-bezier' && config.bezier) {
    return {
      x1: clampUnitX(config.bezier.x1),
      y1: Number.isFinite(config.bezier.y1) ? config.bezier.y1 : 0,
      x2: clampUnitX(config.bezier.x2),
      y2: Number.isFinite(config.bezier.y2) ? config.bezier.y2 : 1,
    }
  }
  if (easing === 'hold') {
    return { x1: 0, y1: 0, x2: 1, y2: 0 }
  }
  if (easing === 'spring' || easing === 'cubic-bezier') {
    return { ...PRESET_BEZIERS['ease-in-out'] }
  }
  return { ...PRESET_BEZIERS[easing] }
}

/**
 * Extract a property-independent normalized ease curve from a scalar keyframe.
 * Operates strictly on keyframe handle metadata (never evaluates frame interpolation).
 */
export function copyScalarEase(
  keyframe: Pick<Keyframe, 'easing' | 'easingConfig'>,
  linkMode: HandleLinkMode = 'locked',
): NormalizedEaseCurve {
  const bezier = resolveScalarBezier(keyframe.easing, keyframe.easingConfig)
  const outInfluence = clampInfluence(bezier.x1 * 100)
  const inInfluence = clampInfluence((1 - bezier.x2) * 100)
  const outSpeedRatio = bezier.x1 > 1e-4 ? Math.max(0, bezier.y1 / bezier.x1) : 0
  const inSpan = 1 - bezier.x2
  const inSpeedRatio = inSpan > 1e-4 ? Math.max(0, (1 - bezier.y2) / inSpan) : 0
  return {
    sourceEasing: keyframe.easing,
    bezier,
    incomingInfluence: inInfluence,
    outgoingInfluence: outInfluence,
    incomingSpeedRatio: inSpeedRatio,
    outgoingSpeedRatio: outSpeedRatio,
    linkMode,
  }
}

function vectorSegmentAverageSpeed(
  left: VectorKeyframe | undefined,
  right: VectorKeyframe | undefined,
  fps: number,
): number {
  if (!left || !right || right.frame <= left.frame) return 0
  const dist = Math.hypot(right.value.x - left.value.x, right.value.y - left.value.y)
  const duration = (right.frame - left.frame) / Math.max(1, fps)
  return duration > 0 ? dist / duration : 0
}

/**
 * Extract a normalized ease curve from a vector keyframe's temporal ease metadata.
 */
export function copyVectorEase(
  keyframes: readonly VectorKeyframe[],
  keyframeId: string,
  fps: number,
  linkMode: HandleLinkMode = 'locked',
): NormalizedEaseCurve | null {
  const idx = keyframes.findIndex((kf) => kf.id === keyframeId)
  if (idx < 0) return null
  const current = keyframes[idx]!
  const prev = keyframes[idx - 1]
  const next = keyframes[idx + 1]
  const inAvg = vectorSegmentAverageSpeed(prev, current, fps)
  const outAvg = vectorSegmentAverageSpeed(current, next, fps)

  const inInfluence = clampInfluence(current.temporalEase?.in?.influence ?? DEFAULT_TEMPORAL_INFLUENCE)
  const outInfluence = clampInfluence(current.temporalEase?.out?.influence ?? DEFAULT_TEMPORAL_INFLUENCE)
  const inSpeedRatio =
    inAvg > 1e-4 && current.temporalEase?.in
      ? clampSpeed(current.temporalEase.in.speed / inAvg)
      : 0
  const outSpeedRatio =
    outAvg > 1e-4 && current.temporalEase?.out
      ? clampSpeed(current.temporalEase.out.speed / outAvg)
      : 0

  const x1 = clampUnitX(outInfluence / 100)
  const x2 = clampUnitX(1 - inInfluence / 100)
  const bezier: BezierControlPoints = {
    x1,
    y1: x1 * outSpeedRatio,
    x2,
    y2: 1 - (1 - x2) * inSpeedRatio,
  }
  return {
    sourceEasing: 'cubic-bezier',
    bezier,
    incomingInfluence: inInfluence,
    outgoingInfluence: outInfluence,
    incomingSpeedRatio: inSpeedRatio,
    outgoingSpeedRatio: outSpeedRatio,
    linkMode,
  }
}

/**
 * Paste a copied ease curve onto all selected scalar keyframes across any property.
 */
export function pasteEaseToScalarKeyframes(
  keyframes: readonly Keyframe[],
  selectedIds: ReadonlySet<string>,
  curve: NormalizedEaseCurve,
): ScalarEaseUpdate[] {
  const updates: ScalarEaseUpdate[] = []
  for (const kf of keyframes) {
    if (!selectedIds.has(kf.id)) continue
    if (curve.sourceEasing === 'hold') {
      updates.push({ keyframeId: kf.id, easing: 'hold', easingConfig: undefined })
    } else {
      updates.push({
        keyframeId: kf.id,
        easing: 'cubic-bezier',
        easingConfig: {
          type: 'cubic-bezier',
          bezier: { ...curve.bezier },
        },
      })
    }
  }
  return updates
}

/**
 * Paste a copied ease curve onto all selected vector keyframes, scaling velocity handles
 * proportionally to each target segment's average speed so motion shape transfers cleanly.
 */
export function pasteEaseToVectorKeyframes(
  keyframes: readonly VectorKeyframe[],
  selectedIds: ReadonlySet<string>,
  curve: NormalizedEaseCurve,
  fps: number,
): VectorEaseUpdate[] {
  const updates: VectorEaseUpdate[] = []
  for (let i = 0; i < keyframes.length; i++) {
    const kf = keyframes[i]!
    if (!selectedIds.has(kf.id)) continue
    const prev = keyframes[i - 1]
    const next = keyframes[i + 1]
    const temporalEase: TemporalEase = {}
    if (prev) {
      const avg = vectorSegmentAverageSpeed(prev, kf, fps)
      temporalEase.in = {
        speed: clampSpeed(avg * curve.incomingSpeedRatio),
        influence: clampInfluence(curve.incomingInfluence),
      }
    }
    if (next) {
      const avg = vectorSegmentAverageSpeed(kf, next, fps)
      temporalEase.out = {
        speed: clampSpeed(avg * curve.outgoingSpeedRatio),
        influence: clampInfluence(curve.outgoingInfluence),
      }
    }
    updates.push({ keyframeId: kf.id, temporalEase })
  }
  return updates
}

export interface CoupledBezierUpdateResult {
  readonly prevSegment?: BezierControlPoints
  readonly nextSegment?: BezierControlPoints
  readonly linkMode: HandleLinkMode
}

/**
 * Update incoming or outgoing Bézier handle metadata around a keyframe anchor.
 *
 * - When `altKey` is held or `linkMode === 'broken'`, only the dragged handle updates and
 *   handle continuity becomes `'broken'`.
 * - When `linkMode === 'locked'` and `!altKey`, the opposite handle's slope mirrors the
 *   dragged handle's slope smoothly while preserving its own horizontal influence span.
 */
export function updateCoupledBezierHandle(params: {
  readonly prevSegment?: BezierControlPoints
  readonly nextSegment?: BezierControlPoints
  readonly side: 'in' | 'out'
  readonly newX: number
  readonly newY: number
  readonly linkMode: HandleLinkMode
  readonly altKey?: boolean
}): CoupledBezierUpdateResult {
  const effectiveLinkMode: HandleLinkMode = params.altKey ? 'broken' : params.linkMode
  const x = clampUnitX(params.newX)
  const y = Number.isFinite(params.newY) ? params.newY : 0

  if (params.side === 'out') {
    const nextSegment: BezierControlPoints | undefined = params.nextSegment
      ? { ...params.nextSegment, x1: x, y1: y }
      : undefined
    let prevSegment = params.prevSegment
    if (effectiveLinkMode === 'locked' && prevSegment) {
      const slope = x > 1e-4 ? y / x : 0
      const inSpan = Math.max(0.01, 1 - prevSegment.x2)
      prevSegment = {
        ...prevSegment,
        y2: 1 - slope * inSpan,
      }
    }
    return { prevSegment, nextSegment, linkMode: effectiveLinkMode }
  }

  const prevSegment: BezierControlPoints | undefined = params.prevSegment
    ? { ...params.prevSegment, x2: x, y2: y }
    : undefined
  let nextSegment = params.nextSegment
  if (effectiveLinkMode === 'locked' && nextSegment) {
    const inSpan = Math.max(1e-4, 1 - x)
    const slope = (1 - y) / inSpan
    const outSpan = Math.max(0.01, nextSegment.x1)
    nextSegment = {
      ...nextSegment,
      y1: slope * outSpan,
    }
  }
  return { prevSegment, nextSegment, linkMode: effectiveLinkMode }
}

export interface TemporalHandleUpdateResult {
  readonly temporalEase: TemporalEase
  readonly linkMode: HandleLinkMode
}

/**
 * Update incoming or outgoing temporal speed/influence handle on a vector keyframe.
 *
 * When locked (and `altKey` is not held), editing speed mirrors onto the opposite handle
 * to preserve C1 velocity continuity across the keyframe; breaking (or holding Alt) lets
 * incoming and outgoing speed and influence diverge independently.
 */
export function updateTemporalEaseHandle(params: {
  readonly current?: TemporalEase
  readonly incomingFallback: TemporalEaseHandle
  readonly outgoingFallback: TemporalEaseHandle
  readonly side: 'in' | 'out'
  readonly field: keyof TemporalEaseHandle
  readonly value: number
  readonly hasPrevious: boolean
  readonly hasNext: boolean
  readonly linkMode: HandleLinkMode
  readonly altKey?: boolean
}): TemporalHandleUpdateResult {
  const effectiveLinkMode: HandleLinkMode = params.altKey ? 'broken' : params.linkMode
  const incoming: TemporalEaseHandle = params.current?.in ?? params.incomingFallback
  const outgoing: TemporalEaseHandle = params.current?.out ?? params.outgoingFallback
  const clamped =
    params.field === 'influence' ? clampInfluence(params.value) : clampSpeed(params.value)

  const nextIn: TemporalEaseHandle =
    params.side === 'in' ? { ...incoming, [params.field]: clamped } : { ...incoming }
  const nextOut: TemporalEaseHandle =
    params.side === 'out' ? { ...outgoing, [params.field]: clamped } : { ...outgoing }

  if (effectiveLinkMode === 'locked' && params.field === 'speed') {
    if (params.side === 'in' && params.hasNext) {
      nextOut.speed = clamped
    } else if (params.side === 'out' && params.hasPrevious) {
      nextIn.speed = clamped
    }
  }

  const temporalEase: TemporalEase = {}
  if (params.hasPrevious) temporalEase.in = nextIn
  if (params.hasNext) temporalEase.out = nextOut
  return { temporalEase, linkMode: effectiveLinkMode }
}

/**
 * Detect whether a keyframe's incoming and outgoing temporal handles are currently continuous
 * (matching speed within tolerance) or broken.
 */
export function inferTemporalHandleLinkMode(
  incoming: TemporalEaseHandle,
  outgoing: TemporalEaseHandle,
  hasPrevious: boolean,
  hasNext: boolean,
): HandleLinkMode {
  if (!hasPrevious || !hasNext) return 'locked'
  return Math.abs(incoming.speed - outgoing.speed) <= 0.5 ? 'locked' : 'broken'
}

export function formatEaseSummary(curve: NormalizedEaseCurve): string {
  const { x1, y1, x2, y2 } = curve.bezier
  return `cubic-bezier(${x1.toFixed(2)}, ${y1.toFixed(2)}, ${x2.toFixed(2)}, ${y2.toFixed(2)})`
}
