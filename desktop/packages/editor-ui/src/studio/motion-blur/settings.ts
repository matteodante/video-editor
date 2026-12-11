import type { TimelineItem } from '@/types/timeline'
import type { FlowDetail, FlowEdges, MotionBlurSettings, ShutterDegrees, SmoothSlowMotion } from './types'

export const MAX_SHUTTER_DEGREES = 360

export const DEFAULT_SHUTTER_DEGREES: ShutterDegrees = 180

export const AMOUNT_STEP = 0.05

export function isShutterDegrees(value: unknown): value is ShutterDegrees {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= MAX_SHUTTER_DEGREES
}

export function amountOfShutter(degrees: ShutterDegrees): number {
  return degrees / MAX_SHUTTER_DEGREES
}

export function shutterOfAmount(amount: number): ShutterDegrees {
  const stepsInOne = Math.round(1 / AMOUNT_STEP)
  const steps = Math.min(Math.max(Math.round(amount * stepsInOne), 0), stepsInOne)
  return (steps * MAX_SHUTTER_DEGREES) / stepsInOne
}

export const SMOOTH_SLOW_MOTION: readonly SmoothSlowMotion[] = ['blend', 'optical-flow']

export function isSmoothSlowMotion(value: unknown): value is SmoothSlowMotion {
  return SMOOTH_SLOW_MOTION.some((mode) => mode === value)
}

export const FLOW_DETAILS: readonly FlowDetail[] = ['normal', 'high']

export const FLOW_EDGES: readonly FlowEdges[] = ['mix', 'nearest']

export function isFlowDetail(value: unknown): value is FlowDetail {
  return FLOW_DETAILS.some((detail) => detail === value)
}

export function isFlowEdges(value: unknown): value is FlowEdges {
  return FLOW_EDGES.some((edges) => edges === value)
}

export function flowSettingsOf(
  smoothSlowMotion: SmoothSlowMotion | undefined,
  value: { flowDetail?: unknown; flowEdges?: unknown },
): Pick<MotionBlurSettings, 'flowDetail' | 'flowEdges'> {
  if (smoothSlowMotion !== 'optical-flow') return {}
  return {
    ...(isFlowDetail(value.flowDetail) && value.flowDetail !== FLOW_DETAILS[0] ? { flowDetail: value.flowDetail } : {}),
    ...(isFlowEdges(value.flowEdges) && value.flowEdges !== FLOW_EDGES[0] ? { flowEdges: value.flowEdges } : {}),
  }
}

function storedSmoothSlowMotion(value: { smoothSlowMotion?: unknown; blendSlowMotion?: unknown }): SmoothSlowMotion | undefined {
  if (isSmoothSlowMotion(value.smoothSlowMotion)) return value.smoothSlowMotion
  return value.blendSlowMotion === true ? 'blend' : undefined
}

function normalizeMotionBlur(value: unknown): MotionBlurSettings | undefined {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return undefined
  const stored = value as {
    shutterDegrees?: unknown
    smoothSlowMotion?: unknown
    blendSlowMotion?: unknown
    flowDetail?: unknown
    flowEdges?: unknown
  }
  const smoothSlowMotion = storedSmoothSlowMotion(stored)
  return {
    shutterDegrees: isShutterDegrees(stored.shutterDegrees) ? stored.shutterDegrees : DEFAULT_SHUTTER_DEGREES,
    ...(smoothSlowMotion !== undefined ? { smoothSlowMotion } : {}),
    ...flowSettingsOf(smoothSlowMotion, stored),
  }
}

export function canHoldMotionBlur(item: TimelineItem): boolean {
  return item.type === 'video' && item.isReversed !== true && item.compositionId === undefined
}

export function normalizeMotionBlurField(item: TimelineItem): void {
  const carrier = item as { motionBlur?: unknown }
  if (!('motionBlur' in carrier)) return
  if (!canHoldMotionBlur(item)) {
    delete carrier.motionBlur
    return
  }
  const normalized = normalizeMotionBlur(carrier.motionBlur)
  if (normalized === undefined) {
    delete carrier.motionBlur
  } else {
    carrier.motionBlur = normalized
  }
}
