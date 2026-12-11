import type { MulticamCut, MulticamGridLayout } from './types'

export interface MulticamGridDimensions {
  cols: number
  rows: number
  capacity: number
}

export interface MulticamGridCellRect {
  angleIndex: number
  row: number
  col: number
  leftPercent: number
  topPercent: number
  widthPercent: number
  heightPercent: number
  isActive: boolean
}

export function layoutForAngleCount(angleCount: number): MulticamGridLayout {
  return angleCount <= 4 ? '2x2' : '3x3'
}

export function getMulticamGridDimensions(layout: MulticamGridLayout): MulticamGridDimensions {
  if (layout === '3x3') {
    return { cols: 3, rows: 3, capacity: 9 }
  }
  return { cols: 2, rows: 2, capacity: 4 }
}

export function computeMulticamGridCells(
  layout: MulticamGridLayout,
  activeAngle: number,
): MulticamGridCellRect[] {
  const { cols, rows } = getMulticamGridDimensions(layout)
  const widthPercent = 100 / cols
  const heightPercent = 100 / rows
  const cells: MulticamGridCellRect[] = []
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      const angleIndex = row * cols + col
      cells.push({
        angleIndex,
        row,
        col,
        leftPercent: col * widthPercent,
        topPercent: row * heightPercent,
        widthPercent,
        heightPercent,
        isActive: angleIndex === activeAngle,
      })
    }
  }
  return cells
}

/**
 * Mirrors Rust `editor_engine::render_graph::multicam::angle_at_normalized_point`:
 * maps normalized `(nx, ny)` in `[0, 1)` to zero-based camera angle index.
 */
export function angleAtNormalizedPoint(
  layout: MulticamGridLayout,
  nx: number,
  ny: number,
): number | null {
  if (!Number.isFinite(nx) || !Number.isFinite(ny) || nx < 0 || nx >= 1 || ny < 0 || ny >= 1) {
    return null
  }
  const { cols, rows } = getMulticamGridDimensions(layout)
  const col = Math.min(cols - 1, Math.floor(nx * cols))
  const row = Math.min(rows - 1, Math.floor(ny * rows))
  return row * cols + col
}

/**
 * Maps number keys `'1'..'9'` (or Numpad `'Numpad1'..'Numpad9'`) to zero-based angle index `0..8`.
 */
export function angleIndexFromKeyEvent(
  event: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey' | 'altKey'>,
  angleCount: number,
): number | null {
  if (event.ctrlKey || event.metaKey || event.altKey) {
    return null
  }
  let digit: number | null = null
  if (event.key.length === 1 && event.key >= '1' && event.key <= '9') {
    digit = Number(event.key)
  } else if (/^Digit[1-9]$/.test(event.code)) {
    digit = Number(event.code.slice(5))
  } else if (/^Numpad[1-9]$/.test(event.code)) {
    digit = Number(event.code.slice(6))
  }
  if (digit === null) return null
  const idx = digit - 1
  return idx >= 0 && idx < angleCount ? idx : null
}

/**
 * Resolves the active camera angle at `timelineFrame` given sorted cuts and default `baseAngle`.
 */
export function resolveActiveAngleAtFrame(
  cuts: readonly MulticamCut[],
  baseAngle: number,
  timelineFrame: number,
): number {
  let active = baseAngle
  for (const cut of cuts) {
    if (cut.timelineFrame <= timelineFrame) {
      active = cut.angleIndex
    } else {
      break
    }
  }
  return active
}

/**
 * Pure mirror of Rust `MulticamSequence::record_cut`: sorts ascending and coalesces duplicate frames.
 */
export function upsertMulticamCut(
  cuts: readonly MulticamCut[],
  timelineFrame: number,
  angleIndex: number,
): MulticamCut[] {
  const next = cuts.filter((c) => c.timelineFrame !== timelineFrame)
  next.push({ timelineFrame, angleIndex })
  next.sort((a, b) => a.timelineFrame - b.timelineFrame)
  return next
}
