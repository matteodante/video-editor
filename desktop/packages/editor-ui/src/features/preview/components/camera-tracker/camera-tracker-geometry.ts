import type {
  CameraSolveResult,
  HoveredTargetTriangle,
  ProjectedTrackPoint,
  SolvedCameraPose,
} from './camera-tracker-types'

export const CAMERA_TRACKER_OVERLAY_PADDING = 20

export function projectToOverlayCanvas(
  pt: [number, number],
  scale: number,
  padding = CAMERA_TRACKER_OVERLAY_PADDING,
): [number, number] {
  return [pt[0] * scale + padding, pt[1] * scale + padding]
}

export function overlayCanvasToProject(
  pt: [number, number],
  scale: number,
  padding = CAMERA_TRACKER_OVERLAY_PADDING,
): [number, number] {
  const safeScale = scale > 1e-6 ? scale : 1
  return [(pt[0] - padding) / safeScale, (pt[1] - padding) / safeScale]
}

export function findPoseAtFrame(
  solve: CameraSolveResult,
  frame: number,
): SolvedCameraPose | null {
  if (solve.poses.length === 0) return null
  const exact = solve.poses.find((p) => p.frame === frame)
  if (exact) return exact
  // Clamp to nearest solved pose for smooth scrub preview.
  let best = solve.poses[0]!
  let bestDist = Math.abs(best.frame - frame)
  for (let i = 1; i < solve.poses.length; i++) {
    const p = solve.poses[i]!
    const d = Math.abs(p.frame - frame)
    if (d < bestDist) {
      bestDist = d
      best = p
    }
  }
  return best
}

export function projectWorldPoint(
  pose: SolvedCameraPose,
  worldPoint: [number, number, number],
  focalLengthPx: number,
  principalPoint: [number, number],
): { screenPos: [number, number]; depth: number } | null {
  const r = pose.rotationW2c
  const t = pose.translationW2c
  if (r.length < 9) return null
  const [wx, wy, wz] = worldPoint
  const cx = r[0]! * wx + r[1]! * wy + r[2]! * wz + t[0]
  const cy = r[3]! * wx + r[4]! * wy + r[5]! * wz + t[1]
  const cz = r[6]! * wx + r[7]! * wy + r[8]! * wz + t[2]
  if (!Number.isFinite(cz) || cz <= 1e-4) return null
  const u = principalPoint[0] + (focalLengthPx * cx) / cz
  const v = principalPoint[1] + (focalLengthPx * cy) / cz
  if (!Number.isFinite(u) || !Number.isFinite(v)) return null
  return { screenPos: [u, v], depth: cz }
}

export function projectSolvePointsAtFrame(
  solve: CameraSolveResult,
  frame: number,
): ProjectedTrackPoint[] {
  const pose = findPoseAtFrame(solve, frame)
  if (!pose) return []
  const out: ProjectedTrackPoint[] = []
  for (const pt of solve.points3d) {
    const proj = projectWorldPoint(pose, pt.position, solve.focalLengthPx, solve.principalPoint)
    if (!proj) continue
    if (
      proj.screenPos[0] < -32 ||
      proj.screenPos[1] < -32 ||
      proj.screenPos[0] > solve.width + 32 ||
      proj.screenPos[1] > solve.height + 32
    ) {
      continue
    }
    const obsAtFrame = pt.observations.find((o) => o.frame === pose.frame)
    out.push({
      id: pt.id,
      screenPos: proj.screenPos,
      depth: proj.depth,
      errorPx: obsAtFrame ? obsAtFrame.reprojectionErrorPx : pt.meanReprojectionErrorPx,
      worldPos: pt.position,
    })
  }
  return out
}

export function colorForTrackPoint(
  point: ProjectedTrackPoint,
  minDepth: number,
  maxDepth: number,
  colorMode: 'depth' | 'error',
): string {
  if (colorMode === 'error') {
    if (point.errorPx <= 0.5) return '#34d399'
    if (point.errorPx <= 1.0) return '#22d3ee'
    if (point.errorPx <= 2.0) return '#fbbf24'
    return '#f87171'
  }
  const span = Math.max(maxDepth - minDepth, 1e-4)
  const t = Math.max(0, Math.min(1, (point.depth - minDepth) / span))
  // Near = warm amber/cyan -> Far = cool indigo
  const hue = Math.round(160 + t * 90)
  const sat = point.errorPx > 1.5 ? 75 : 88
  const light = point.errorPx > 1.5 ? 55 : 62
  return `hsl(${hue}, ${sat}%, ${light}%)`
}

function pointInTriangle2D(
  p: [number, number],
  a: [number, number],
  b: [number, number],
  c: [number, number],
): boolean {
  const s1 = (p[0] - b[0]) * (a[1] - b[1]) - (a[0] - b[0]) * (p[1] - b[1])
  const s2 = (p[0] - c[0]) * (b[1] - c[1]) - (b[0] - c[0]) * (p[1] - c[1])
  const s3 = (p[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (p[1] - a[1])
  const hasNeg = s1 < 0 || s2 < 0 || s3 < 0
  const hasPos = s1 > 0 || s2 > 0 || s3 > 0
  return !(hasNeg && hasPos)
}

function cross3(
  a: [number, number, number],
  b: [number, number, number],
): [number, number, number] {
  return [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ]
}

function sub3(
  a: [number, number, number],
  b: [number, number, number],
): [number, number, number] {
  return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

function normalize3(v: [number, number, number]): [number, number, number] | null {
  const len = Math.hypot(v[0], v[1], v[2])
  if (!Number.isFinite(len) || len < 1e-8) return null
  return [v[0] / len, v[1] / len, v[2] / len]
}

/**
 * Finds the best non-degenerate triangle of 3 nearby visible 3D track points around `cursorProjectPt`
 * for the After Effects-style hover bullseye target plane picker.
 */
export function findNearestCoplanarTriangle(
  cursorProjectPt: [number, number],
  points: ProjectedTrackPoint[],
  maxSearchRadiusPx = 260,
): HoveredTargetTriangle | null {
  if (points.length < 3) return null

  const ranked = points
    .map((pt) => {
      const dx = pt.screenPos[0] - cursorProjectPt[0]
      const dy = pt.screenPos[1] - cursorProjectPt[1]
      return { pt, dist: Math.hypot(dx, dy) }
    })
    .filter((entry) => entry.dist <= maxSearchRadiusPx)
    .sort((a, b) => a.dist - b.dist)
    .slice(0, 12)

  if (ranked.length < 3) return null

  let bestInside: { tri: HoveredTargetTriangle; score: number } | null = null
  let bestFallback: { tri: HoveredTargetTriangle; score: number } | null = null

  for (let i = 0; i < ranked.length; i++) {
    for (let j = i + 1; j < ranked.length; j++) {
      for (let k = j + 1; k < ranked.length; k++) {
        const a = ranked[i]!.pt
        const b = ranked[j]!.pt
        const c = ranked[k]!.pt

        // Screen-space area check to skip collinear slivers
        const area2 = Math.abs(
          (b.screenPos[0] - a.screenPos[0]) * (c.screenPos[1] - a.screenPos[1]) -
            (c.screenPos[0] - a.screenPos[0]) * (b.screenPos[1] - a.screenPos[1]),
        )
        if (area2 < 80) continue

        // 3D normal check to skip degenerate 3D triangles
        const normal = normalize3(
          cross3(sub3(b.worldPos, a.worldPos), sub3(c.worldPos, a.worldPos)),
        )
        if (!normal) continue

        const centroid2d: [number, number] = [
          (a.screenPos[0] + b.screenPos[0] + c.screenPos[0]) / 3,
          (a.screenPos[1] + b.screenPos[1] + c.screenPos[1]) / 3,
        ]
        const planeCenter3d: [number, number, number] = [
          (a.worldPos[0] + b.worldPos[0] + c.worldPos[0]) / 3,
          (a.worldPos[1] + b.worldPos[1] + c.worldPos[1]) / 3,
          (a.worldPos[2] + b.worldPos[2] + c.worldPos[2]) / 3,
        ]

        const tri: HoveredTargetTriangle = {
          pointIds: [a.id, b.id, c.id],
          screenTriangle: [a.screenPos, b.screenPos, c.screenPos],
          centroid2d,
          planeCenter3d,
          normal3d: normal,
        }

        const avgDist = (ranked[i]!.dist + ranked[j]!.dist + ranked[k]!.dist) / 3
        const centroidDist = Math.hypot(
          centroid2d[0] - cursorProjectPt[0],
          centroid2d[1] - cursorProjectPt[1],
        )
        const depthSpread =
          Math.max(a.depth, b.depth, c.depth) - Math.min(a.depth, b.depth, c.depth)
        const score = centroidDist + 0.5 * avgDist + 0.05 * depthSpread

        if (pointInTriangle2D(cursorProjectPt, a.screenPos, b.screenPos, c.screenPos)) {
          if (!bestInside || score < bestInside.score) {
            bestInside = { tri, score }
          }
        } else if (!bestFallback || score < bestFallback.score) {
          bestFallback = { tri, score }
        }
      }
    }
  }

  return bestInside?.tri ?? bestFallback?.tri ?? null
}

/**
 * Generates a projected 3D bullseye ring polygon lying on the hovered plane so the target visually
 * foreshortens in perspective to match the fitted plane orientation.
 */
export function buildProjectedBullseyeRing(
  pose: SolvedCameraPose,
  center3d: [number, number, number],
  normal3d: [number, number, number],
  radiusWorld: number,
  focalLengthPx: number,
  principalPoint: [number, number],
  segments = 24,
): [number, number][] {
  const n = normalize3(normal3d)
  if (!n) return []
  const ref: [number, number, number] = Math.abs(n[0]) < 0.85 ? [1, 0, 0] : [0, 1, 0]
  const u = normalize3(cross3(n, ref))
  if (!u) return []
  const v = normalize3(cross3(n, u))
  if (!v) return []

  const ring: [number, number][] = []
  for (let i = 0; i < segments; i++) {
    const angle = (i / segments) * Math.PI * 2
    const ca = Math.cos(angle) * radiusWorld
    const sa = Math.sin(angle) * radiusWorld
    const wp: [number, number, number] = [
      center3d[0] + u[0] * ca + v[0] * sa,
      center3d[1] + u[1] * ca + v[1] * sa,
      center3d[2] + u[2] * ca + v[2] * sa,
    ]
    const proj = projectWorldPoint(pose, wp, focalLengthPx, principalPoint)
    if (proj) {
      ring.push(proj.screenPos)
    }
  }
  return ring
}
