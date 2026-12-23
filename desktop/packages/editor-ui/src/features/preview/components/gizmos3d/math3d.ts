/**
 * Gizmo geometry and interactive camera orbit/pan/dolly math over the matrices the engine
 * returns (`session.scene3dLayout`), in Rust `editor-core::scene3d` conventions:
 * - Composition-centered world: +X right, +Y down, +Z into screen
 * - wgpu NDC: X in [-1, 1], Y in [-1, 1] (top = +1), Z in [0, 1]
 */

export type Vec3 = readonly [number, number, number]

/** Column-major 4x4 matrix (16 numbers). */
export type Mat4 = readonly number[]

export type CameraNodeMode = 'oneNode' | 'twoNode'

export type CameraViewPreset =
  | 'activeCamera'
  | 'top'
  | 'bottom'
  | 'front'
  | 'back'
  | 'left'
  | 'right'
  | 'customView1'
  | 'customView2'
  | 'customView3'


export type GizmoMode3D = 'translate' | 'rotate' | 'scale'

export type GizmoAxis3D = 'x' | 'y' | 'z'

export type CameraNavMode = 'orbit' | 'pan' | 'dolly'

export interface Transform3DState {
  is3d: boolean
  collapseTransformations: boolean
  position: Vec3
  anchor: Vec3
  scale: Vec3
  rotation: Vec3
  orientation: Vec3
}

interface CameraDepthOfFieldState {
  enabled: boolean
  focusDistance: number
  aperture: number
  blurLevel: number
  fStop: number
}

export interface Camera3DState {
  id: string
  name: string
  from: number
  durationInFrames: number
  mode: CameraNodeMode
  position: Vec3
  pointOfInterest: Vec3
  orientation: Vec3
  rotation: Vec3
  focalLengthMm: number
  filmSizeMm: number
  /** Overrides the focal length when set; the lens in canvas pixels. */
  zoomPx: number | null
  nearPlane: number
  farPlane: number
  dof: CameraDepthOfFieldState
  enabled: boolean
}

export interface CustomCameraOrbit {
  yawDeg: number
  pitchDeg: number
  distance: number
  target: Vec3
}

export interface ProjectedPoint {
  x: number
  y: number
  ndcZ: number
}

export const CAMERA_VIEW_PRESETS: readonly CameraViewPreset[] = [
  'activeCamera',
  'top',
  'front',
  'left',
  'right',
  'customView1',
  'customView2',
  'customView3',
]

export function vec3Add(a: Vec3, b: Vec3): Vec3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

export function vec3Scale(v: Vec3, s: number): Vec3 {
  return [v[0] * s, v[1] * s, v[2] * s]
}

export function projectPointToViewport(
  viewProj: Mat4,
  worldPos: Vec3,
  viewport: readonly [number, number],
): ProjectedPoint | null {
  const x = worldPos[0]
  const y = worldPos[1]
  const z = worldPos[2]
  const row = (i: number) =>
    viewProj[i]! * x + viewProj[i + 4]! * y + viewProj[i + 8]! * z + viewProj[i + 12]!
  const cx = row(0)
  const cy = row(1)
  const cz = row(2)
  const cw = row(3)
  if (Math.abs(cw) < 1e-6 || cw < 0) return null
  const ndcX = cx / cw
  const ndcY = cy / cw
  const ndcZ = cz / cw
  return {
    x: (ndcX * 0.5 + 0.5) * viewport[0],
    y: (0.5 - ndcY * 0.5) * viewport[1],
    ndcZ,
  }
}

export function axisUnitVector(axis: GizmoAxis3D): Vec3 {
  if (axis === 'x') return [1, 0, 0]
  if (axis === 'y') return [0, 1, 0]
  return [0, 0, 1]
}

/** Projects a 3D rotation ring around `axis` centered at `origin` into 2D polyline points. */
export function projectRotationRingPoints(
  viewProj: Mat4,
  origin: Vec3,
  axis: GizmoAxis3D,
  radius: number,
  viewport: readonly [number, number],
  segments = 36,
): ProjectedPoint[] {
  const u: Vec3 = axis === 'x' ? [0, 1, 0] : [1, 0, 0]
  const v: Vec3 = axis === 'z' ? [0, 1, 0] : [0, 0, 1]
  const pts: ProjectedPoint[] = []
  for (let i = 0; i <= segments; i++) {
    const theta = (i / segments) * Math.PI * 2
    const c = Math.cos(theta) * radius
    const s = Math.sin(theta) * radius
    const world: Vec3 = [
      origin[0] + u[0] * c + v[0] * s,
      origin[1] + u[1] * c + v[1] * s,
      origin[2] + u[2] * c + v[2] * s,
    ]
    const proj = projectPointToViewport(viewProj, world, viewport)
    if (proj) pts.push(proj)
  }
  return pts
}

/** Converts a 2D viewport pointer delta `(dx, dy)` along a projected 3D axis into world units. */
export function computeGizmoAxisDelta(
  viewProj: Mat4,
  origin: Vec3,
  axis: GizmoAxis3D,
  pointerDelta: readonly [number, number],
  viewport: readonly [number, number],
  handleLength = 100,
): number {
  const p0 = projectPointToViewport(viewProj, origin, viewport)
  const tip = vec3Add(origin, vec3Scale(axisUnitVector(axis), handleLength))
  const p1 = projectPointToViewport(viewProj, tip, viewport)
  if (!p0 || !p1) return 0
  const ax = p1.x - p0.x
  const ay = p1.y - p0.y
  const lenSq = ax * ax + ay * ay
  if (lenSq < 1e-4) return 0
  const projPx = (pointerDelta[0] * ax + pointerDelta[1] * ay) / lenSq
  return projPx * handleLength
}

/** Interactive orbit drag: updates yaw and pitch (clamped to [-85, 85] deg). */
export function applyCameraOrbitDrag(
  orbit: CustomCameraOrbit,
  dx: number,
  dy: number,
  sensitivityDegPerPx = 0.35,
): CustomCameraOrbit {
  const nextYaw = ((orbit.yawDeg + dx * sensitivityDegPerPx) % 360 + 540) % 360 - 180
  const nextPitch = Math.min(Math.max(orbit.pitchDeg + dy * sensitivityDegPerPx, -85), 85)
  return {
    ...orbit,
    yawDeg: nextYaw,
    pitchDeg: nextPitch,
  }
}

/** Interactive pan drag: translates camera orbit target perpendicular to view direction. */
export function applyCameraPanDrag(
  orbit: CustomCameraOrbit,
  dx: number,
  dy: number,
  panScale = 1.0,
): CustomCameraOrbit {
  const yaw = (orbit.yawDeg * Math.PI) / 180
  const right: Vec3 = [Math.cos(yaw), 0, -Math.sin(yaw)]
  const down: Vec3 = [0, 1, 0]
  const shift = vec3Add(vec3Scale(right, -dx * panScale), vec3Scale(down, -dy * panScale))
  return {
    ...orbit,
    target: vec3Add(orbit.target, shift),
  }
}

/** Interactive dolly drag / wheel zoom: scales camera orbit distance safely within [50, 20000]. */
export function applyCameraDollyDrag(
  orbit: CustomCameraOrbit,
  deltaY: number,
  dollyFactor = 0.004,
): CustomCameraOrbit {
  const mult = Math.exp(deltaY * dollyFactor)
  const nextDist = Math.min(Math.max(orbit.distance * mult, 50), 20_000)
  return {
    ...orbit,
    distance: nextDist,
  }
}
