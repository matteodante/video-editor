export interface CanvasSize {
  width: number
  height: number
}

export interface CanvasSizeLimits {
  min: CanvasSize
  max: CanvasSize
}

/** Sizes stay even: video encoders refuse odd ones. */
function fitSide(value: number, side: keyof CanvasSize, { min, max }: CanvasSizeLimits): number {
  return Math.max(min[side], Math.min(max[side], Math.round(value / 2) * 2))
}

/** The size after typing one side. With `linked` the other side follows and keeps the shape. */
export function resizeCanvas(
  size: CanvasSize,
  side: keyof CanvasSize,
  value: number,
  linked: boolean,
  limits: CanvasSizeLimits,
): CanvasSize {
  const other = side === 'width' ? 'height' : 'width'
  const typed = fitSide(value, side, limits)
  return {
    ...size,
    [side]: typed,
    ...(linked && size[side] > 0
      ? { [other]: fitSide((size[other] * typed) / size[side], other, limits) }
      : {}),
  }
}
