import type { ShapeStyleFields } from '@/types/timeline'

const DEFAULT_SHAPE_GRADIENT_START_COLOR = '#3b82f6'
export const DEFAULT_SHAPE_GRADIENT_END_COLOR = '#8b5cf6'
export const DEFAULT_SHAPE_GRADIENT_ANGLE = 0

interface ResolvedShapeLinearGradient {
  startColor: string
  endColor: string
  angle: number
}

export type SwappedShapeLinearGradientColors = Pick<
  ShapeStyleFields,
  'fillColor' | 'gradientStartColor' | 'gradientEndColor'
>

function resolveShapeLinearGradient(
  shape: Pick<
    ShapeStyleFields,
    'fillType' | 'fillColor' | 'gradientStartColor' | 'gradientEndColor' | 'gradientAngle'
  >,
): ResolvedShapeLinearGradient | null {
  if (shape.fillType !== 'linear') return null

  return {
    startColor: shape.gradientStartColor || shape.fillColor || DEFAULT_SHAPE_GRADIENT_START_COLOR,
    endColor: shape.gradientEndColor || DEFAULT_SHAPE_GRADIENT_END_COLOR,
    angle: Number.isFinite(shape.gradientAngle)
      ? (shape.gradientAngle ?? DEFAULT_SHAPE_GRADIENT_ANGLE)
      : DEFAULT_SHAPE_GRADIENT_ANGLE,
  }
}

export function getSwappedShapeLinearGradientColors(
  shape: Pick<
    ShapeStyleFields,
    'fillType' | 'fillColor' | 'gradientStartColor' | 'gradientEndColor' | 'gradientAngle'
  >,
): SwappedShapeLinearGradientColors | null {
  const gradient = resolveShapeLinearGradient(shape)
  if (!gradient) return null

  return {
    fillColor: gradient.endColor,
    gradientStartColor: gradient.endColor,
    gradientEndColor: gradient.startColor,
  }
}

