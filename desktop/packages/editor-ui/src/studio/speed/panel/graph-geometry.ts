import { MAX_CURVE_SPEED, MIN_CURVE_SPEED } from '@/studio/speed'

export const SPEED_GRAPH_PLOT_HEIGHT = 150

export const SPEED_GRAPH_MIN_PLOT_HEIGHT = 56

const SPEED_GRAPH_PAD_Y = 8

export const SPEED_GRAPH_SOURCE_ROW_HEIGHT = 18

const SPEED_GRAPH_TICK_ROW_HEIGHT = 16

export const SPEED_GRAPH_ROWS_HEIGHT =
  SPEED_GRAPH_SOURCE_ROW_HEIGHT + SPEED_GRAPH_TICK_ROW_HEIGHT

export function speedGraphHeight(plotHeight: number): number {
  return plotHeight + SPEED_GRAPH_ROWS_HEIGHT
}

const SPEED_GRAPH_RANGE = MAX_CURVE_SPEED - MIN_CURVE_SPEED

export function frameToPlotX(
  frame: number,
  fps: number,
  pixelsPerSecond: number,
  scrollLeft: number,
): number {
  return (frame / fps) * pixelsPerSecond - scrollLeft
}

export function clipFrameToPlotX(
  frame: number,
  clipFrom: number,
  fps: number,
  pixelsPerSecond: number,
  scrollLeft: number,
): number {
  return frameToPlotX(clipFrom + frame, fps, pixelsPerSecond, scrollLeft)
}

export function plotYToSpeed(y: number, plotHeight: number = SPEED_GRAPH_PLOT_HEIGHT): number {
  const usable = plotHeight - 2 * SPEED_GRAPH_PAD_Y
  if (usable <= 0) return MIN_CURVE_SPEED
  const aboveBottom = plotHeight - SPEED_GRAPH_PAD_Y - y
  const ratio = aboveBottom / usable
  const speed = MIN_CURVE_SPEED + Math.min(1, Math.max(0, ratio)) * SPEED_GRAPH_RANGE
  return Math.min(MAX_CURVE_SPEED, Math.max(MIN_CURVE_SPEED, speed))
}

export function speedToPlotY(speed: number, plotHeight: number = SPEED_GRAPH_PLOT_HEIGHT): number {
  const usable = plotHeight - 2 * SPEED_GRAPH_PAD_Y
  const clamped = Math.min(MAX_CURVE_SPEED, Math.max(MIN_CURVE_SPEED, speed))
  const ratio = (clamped - MIN_CURVE_SPEED) / SPEED_GRAPH_RANGE
  return plotHeight - SPEED_GRAPH_PAD_Y - ratio * usable
}

export function tickStep(pixelsPerSecond: number, fps: number, minPixels = 64): number {
  const pixelsPerFrame = pixelsPerSecond / fps
  const steps = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600]
  for (const step of steps) {
    if (step * pixelsPerFrame >= minPixels) return step
  }
  return steps[steps.length - 1]!
}

export function firstTickFrame(startFrame: number, step: number): number {
  return Math.floor(startFrame / step) * step
}
