import {
  PLANAR_CORNER_KEYS,
  type PlanarCornerKey,
  type PlanarQuad,
  type PointTrackBox,
} from './tracker-types'

export type PointBoxHit = 'center' | 'pattern' | 'search' | null
export type PlanarQuadHit = PlanarCornerKey | 'body' | null

export const TRACKER_OVERLAY_PADDING = 20
export const TRACKER_HANDLE_HIT_RADIUS = 12

export function projectToCanvas(
  pt: [number, number],
  scale: number,
  padding = TRACKER_OVERLAY_PADDING,
): [number, number] {
  return [pt[0] * scale + padding, pt[1] * scale + padding]
}

export function canvasToProject(
  pt: [number, number],
  scale: number,
  padding = TRACKER_OVERLAY_PADDING,
): [number, number] {
  const safeScale = scale > 1e-6 ? scale : 1
  return [(pt[0] - padding) / safeScale, (pt[1] - padding) / safeScale]
}

export function createDefaultPointBox(
  projectSize: { width: number; height: number },
  offsetX = 0,
  offsetY = 0,
): PointTrackBox {
  return {
    center: [
      Math.round(projectSize.width * 0.5 + offsetX),
      Math.round(projectSize.height * 0.5 + offsetY),
    ],
    patternRadius: Math.max(12, Math.round(Math.min(projectSize.width, projectSize.height) * 0.035)),
    searchRadius: Math.max(32, Math.round(Math.min(projectSize.width, projectSize.height) * 0.09)),
  }
}

export function createDefaultPlanarQuad(projectSize: {
  width: number
  height: number
}): PlanarQuad {
  const x0 = Math.round(projectSize.width * 0.3)
  const y0 = Math.round(projectSize.height * 0.3)
  const x1 = Math.round(projectSize.width * 0.7)
  const y1 = Math.round(projectSize.height * 0.7)
  return {
    topLeft: [x0, y0],
    topRight: [x1, y0],
    bottomRight: [x1, y1],
    bottomLeft: [x0, y1],
  }
}

export function clampPointBox(
  box: PointTrackBox,
  projectSize: { width: number; height: number },
): PointTrackBox {
  const patternRadius = Math.max(6, Math.min(box.patternRadius, 128))
  const searchRadius = Math.max(patternRadius + 6, Math.min(box.searchRadius, 256))
  return {
    center: [
      Math.max(0, Math.min(projectSize.width, box.center[0])),
      Math.max(0, Math.min(projectSize.height, box.center[1])),
    ],
    patternRadius,
    searchRadius,
  }
}

/**
 * Solves the 3x3 projective homography mapping the unit square [0,1]^2 onto `quad`
 * so the viewport renders a true perspective-foreshortened planar grid.
 */
export function solveUnitSquareHomography(quad: PlanarQuad): readonly number[] | null {
  const [x0, y0] = quad.topLeft
  const [x1, y1] = quad.topRight
  const [x2, y2] = quad.bottomRight
  const [x3, y3] = quad.bottomLeft

  const dx1 = x1 - x2
  const dx2 = x3 - x2
  const sx = x0 - x1 + x2 - x3
  const dy1 = y1 - y2
  const dy2 = y3 - y2
  const sy = y0 - y1 + y2 - y3
  const det = dx1 * dy2 - dy1 * dx2
  if (!Number.isFinite(det) || Math.abs(det) < 1e-8) {
    return null
  }
  const g = (sx * dy2 - sy * dx2) / det
  const h = (dx1 * sy - dy1 * sx) / det
  return [
    x1 - x0 + g * x1,
    x3 - x0 + h * x3,
    x0,
    y1 - y0 + g * y1,
    y3 - y0 + h * y3,
    y0,
    g,
    h,
    1,
  ]
}

export function projectUnitSquarePoint(
  homography: readonly number[],
  u: number,
  v: number,
): [number, number] | null {
  const w = homography[6]! * u + homography[7]! * v + homography[8]!
  if (!Number.isFinite(w) || Math.abs(w) < 1e-8) return null
  const x = (homography[0]! * u + homography[1]! * v + homography[2]!) / w
  const y = (homography[3]! * u + homography[4]! * v + homography[5]!) / w
  return Number.isFinite(x) && Number.isFinite(y) ? [x, y] : null
}

/**
 * Generates interior projective perspective grid segments for a 4-corner planar quad.
 */
export function perspectiveGridLines(
  quad: PlanarQuad,
  divisions = 4,
): Array<[[number, number], [number, number]]> {
  const h = solveUnitSquareHomography(quad)
  if (!h || divisions < 2) return []
  const lines: Array<[[number, number], [number, number]]> = []
  for (let i = 1; i < divisions; i++) {
    const t = i / divisions
    const pTop = projectUnitSquarePoint(h, t, 0)
    const pBot = projectUnitSquarePoint(h, t, 1)
    if (pTop && pBot) lines.push([pTop, pBot])

    const pLeft = projectUnitSquarePoint(h, 0, t)
    const pRight = projectUnitSquarePoint(h, 1, t)
    if (pLeft && pRight) lines.push([pLeft, pRight])
  }
  return lines
}

export function hitTestPointBox(
  px: number,
  py: number,
  box: PointTrackBox,
  scale: number,
  padding = TRACKER_OVERLAY_PADDING,
): PointBoxHit {
  const [cx, cy] = projectToCanvas(box.center, scale, padding)
  const dx = Math.abs(px - cx)
  const dy = Math.abs(py - cy)
  const pr = box.patternRadius * scale
  const sr = box.searchRadius * scale

  // Corner resize handles on search box
  if (Math.abs(dx - sr) <= 8 && Math.abs(dy - sr) <= 8) {
    return 'search'
  }
  // Corner resize handles on pattern box
  if (Math.abs(dx - pr) <= 8 && Math.abs(dy - pr) <= 8) {
    return 'pattern'
  }
  // Center or interior of pattern box drags the tracker point
  if (dx <= Math.max(pr, TRACKER_HANDLE_HIT_RADIUS) && dy <= Math.max(pr, TRACKER_HANDLE_HIT_RADIUS)) {
    return 'center'
  }
  return null
}

function pointInQuad2D(px: number, py: number, pts: [number, number][]): boolean {
  let inside = false
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const xi = pts[i]![0]
    const yi = pts[i]![1]
    const xj = pts[j]![0]
    const yj = pts[j]![1]
    const intersects =
      yi > py !== yj > py && px < ((xj - xi) * (py - yi)) / (yj - yi + 1e-12) + xi
    if (intersects) inside = !inside
  }
  return inside
}

export function hitTestPlanarQuad(
  px: number,
  py: number,
  quad: PlanarQuad,
  scale: number,
  padding = TRACKER_OVERLAY_PADDING,
): PlanarQuadHit {
  const canvasPts: [number, number][] = []
  for (const key of PLANAR_CORNER_KEYS) {
    const pt = projectToCanvas(quad[key], scale, padding)
    canvasPts.push(pt)
    const dx = px - pt[0]
    const dy = py - pt[1]
    if (dx * dx + dy * dy <= TRACKER_HANDLE_HIT_RADIUS * TRACKER_HANDLE_HIT_RADIUS) {
      return key
    }
  }
  if (pointInQuad2D(px, py, canvasPts)) {
    return 'body'
  }
  return null
}
