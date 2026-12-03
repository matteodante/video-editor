export interface FontMetrics {
  ascent: number
  descent: number
}

export interface TextMeasurer {
  measure(text: string, cssFont: string, letterSpacing: number): number
  fontMetrics(cssFont: string): FontMetrics
}

type AnyCanvasContext = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D

export type MeasureWidthFn = (text: string, letterSpacing: number) => number

export function parseFontSizePx(cssFont: string): number {
  const match = /(\d+(?:\.\d+)?)px/.exec(cssFont)
  return match ? parseFloat(match[1]!) : 16
}

export function applyCanvasLetterSpacing(ctx: AnyCanvasContext, letterSpacing: number): void {
  if ('letterSpacing' in ctx) {
    ;(ctx as { letterSpacing: string }).letterSpacing = `${letterSpacing}px`
  }
}

export function createCanvasTextMeasurer(
  ctx: AnyCanvasContext,
  measureWidth?: MeasureWidthFn,
): TextMeasurer {
  if ('fontKerning' in ctx) {
    ;(ctx as { fontKerning: string }).fontKerning = 'normal'
  }
  return {
    measure(text, cssFont, letterSpacing) {
      if (ctx.font !== cssFont) ctx.font = cssFont
      applyCanvasLetterSpacing(ctx, letterSpacing)
      return measureWidth ? measureWidth(text, letterSpacing) : ctx.measureText(text).width
    },
    fontMetrics(cssFont) {
      if (ctx.font !== cssFont) ctx.font = cssFont
      const fontSize = parseFontSizePx(cssFont)
      const metrics = ctx.measureText('Hg')
      return {
        ascent: metrics.fontBoundingBoxAscent || fontSize * 0.8,
        descent: metrics.fontBoundingBoxDescent || fontSize * 0.2,
      }
    },
  }
}
