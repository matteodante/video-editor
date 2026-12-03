export const PREVIEW_QUALITY_LEVELS = [1, 0.5, 0.25] as const

export type QualityLevel = (typeof PREVIEW_QUALITY_LEVELS)[number]

export function isPreviewQualityLevel(value: unknown): value is QualityLevel {
  return PREVIEW_QUALITY_LEVELS.includes(value as QualityLevel)
}

function even(value: number): number {
  const rounded = Math.max(2, Math.round(value))
  return rounded % 2 === 0 ? rounded : rounded + 1
}

export function scalePreviewRenderSize(
  size: { width: number; height: number },
  quality: number,
): { width: number; height: number } {
  if (!(quality > 0 && quality < 1)) return size
  const width = even(size.width * quality)
  return { width, height: even((width / size.width) * size.height) }
}
