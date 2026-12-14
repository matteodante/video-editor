import {
  DEFAULT_BEZIER_POINTS,
  DEFAULT_SPRING_PARAMS,
  type BezierControlPoints,
  type EasingConfig,
  type EasingType,
} from '@/types/keyframe'

const EASING_BEZIER_PRESETS: Partial<Record<EasingType, BezierControlPoints>> = {
  'ease-in': { x1: 1 / 3, y1: 0, x2: 2 / 3, y2: 1 / 3 },
  'ease-out': { x1: 1 / 3, y1: 2 / 3, x2: 2 / 3, y2: 1 },
  'ease-in-out': { x1: 0.45, y1: 0, x2: 0.55, y2: 1 },
}

export function getBezierPresetForEasing(easing: EasingType): BezierControlPoints | null {
  return EASING_BEZIER_PRESETS[easing] ? { ...EASING_BEZIER_PRESETS[easing] } : null
}

export function buildEasingConfig(
  easing: EasingType,
  existingConfig?: EasingConfig,
): EasingConfig | undefined {
  const presetBezier = getBezierPresetForEasing(easing)
  if (presetBezier) {
    return { type: 'cubic-bezier', bezier: presetBezier }
  }

  if (easing === 'cubic-bezier') {
    return {
      type: 'cubic-bezier',
      bezier:
        existingConfig?.type === 'cubic-bezier' && existingConfig.bezier
          ? existingConfig.bezier
          : { ...DEFAULT_BEZIER_POINTS },
    }
  }

  if (easing === 'spring') {
    return {
      type: 'spring',
      spring:
        existingConfig?.type === 'spring' && existingConfig.spring
          ? existingConfig.spring
          : { ...DEFAULT_SPRING_PARAMS },
    }
  }

  return undefined
}
